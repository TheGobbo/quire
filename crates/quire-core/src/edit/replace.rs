use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::bounds::MAX_PAGE_TITLE_CHARS;
use crate::model::{
    AssetId, Block, ImageSpec, Inline, LiteraryNode, MAX_IMAGE_CAPTION_CHARS, NodeId, Work,
    validate_text_field,
};

use super::EditError;
use super::capacity::{EditBudget, EditGrowth};
use super::finder::{Finder, Hit, NOTE_MARK};
use super::markup::{check_markup_growth, escaped_text_bytes, markup_bytes};
use super::scoped_captions::CaptionScope;
use super::smarten::SmartRule;
use super::splice::compute_diff_hunks;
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
    #[cfg_attr(feature = "schemars", schemars(description = "Null for title."))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    /// 0-based index of this change among all unfiltered changes in the item (`DiffSegment.ordinal`).
    #[cfg_attr(feature = "schemars", schemars(description = "Zero-based."))]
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
    /// What this leaf's part of the change becomes, when a pattern crosses leaves or takes in a
    /// line break. Text it puts back stays in the leaf it was caught in, and a break that becomes
    /// a space stays a break. Absent, the first leaf takes the whole result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub after: Option<String>,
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
    /// Every match in scope (titles included when asked), not only the sampled ones.
    pub replacements: usize,
    pub affected_nodes: Vec<NodeId>,
    /// Matches per node (including container subtree sums when `is_container == true`), in reading order.
    #[serde(default)]
    pub by_node: Vec<NodeMatchCount>,
    /// Changed items (titles and blocks) the sample window selects from.
    #[serde(default)]
    pub samples_total: usize,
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
    /// The title as it reads before this run.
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
/// index range `[block_start, block_end)`, skipping `offset` and keeping at most `limit`
/// (capped at [`MAX_SAMPLE_LIMIT`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct SampleWindow {
    /// Only this node's items.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub node_id: Option<NodeId>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub offset: usize,
    #[serde(default = "default_sample_limit")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 200)))]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub limit: usize,
    /// Optional inclusive starting block index filter.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Inclusive."))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_start: Option<usize>,
    /// Optional exclusive ending block index filter.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Exclusive."))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_end: Option<usize>,
}

pub const MAX_SAMPLE_LIMIT: usize = 200;

fn default_sample_limit() -> usize {
    20
}

impl Default for SampleWindow {
    fn default() -> Self {
        Self {
            node_id: None,
            offset: 0,
            limit: default_sample_limit(),
            block_start: None,
            block_end: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Specific change occurrences to exclude from this run.
    #[serde(default)]
    pub skip: Option<Vec<ChangeOccurrence>>,
    /// Apply ONLY these specific change occurrences (mutually exclusive with `skip`).
    #[serde(default)]
    pub only: Option<Vec<ChangeOccurrence>>,
}

/// A run of a sample's text: unchanged when `after` is `None`, else `text` becomes `after`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DiffSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub rule: Option<SmartRule>,
    /// 0-based occurrence index among all changes in the item.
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
    /// Substitutions (smart typography) or matches (replace) in the whole block.
    #[serde(default)]
    pub count: usize,
    /// Smart-typography rules that change this block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SmartRule>,
    /// Every change in the block with word-aligned context; `before`/`after` are this flattened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<DiffSegment>,
}

/// Picks which changed items become samples, counting every changed item it is offered.
pub(super) struct SampleCursor {
    window: SampleWindow,
    /// Changed items seen so far that pass the node/block-range filter.
    pub(super) seen: usize,
}

impl SampleCursor {
    pub(super) fn new(window: SampleWindow) -> Self {
        Self {
            window: SampleWindow {
                limit: window.limit.min(MAX_SAMPLE_LIMIT),
                ..window
            },
            seen: 0,
        }
    }

    fn matches_filter(&self, node_id: NodeId, block_index: Option<usize>) -> bool {
        if !self.window.node_id.is_none_or(|n| n == node_id) {
            return false;
        }
        if self.window.block_start.is_some() || self.window.block_end.is_some() {
            let Some(bi) = block_index else {
                return false;
            };
            if self.window.block_start.is_some_and(|s| bi < s) {
                return false;
            }
            if self.window.block_end.is_some_and(|e| bi >= e) {
                return false;
            }
        }
        true
    }

    /// Whether the next changed item of `(node_id, block_index)` falls inside the window.
    pub(super) fn wants(&self, node_id: NodeId, block_index: Option<usize>) -> bool {
        self.matches_filter(node_id, block_index)
            && self.seen >= self.window.offset
            && self.seen < self.window.offset.saturating_add(self.window.limit)
    }

    /// Counts one changed item of `(node_id, block_index)`.
    pub(super) fn count(&mut self, node_id: NodeId, block_index: Option<usize>) {
        if self.matches_filter(node_id, block_index) {
            self.seen += 1;
        }
    }
}

pub(super) fn same_segment(text: String) -> DiffSegment {
    DiffSegment {
        text,
        after: None,
        rule: None,
        ordinal: None,
        plain_start: None,
        plain_end: None,
        marks: Vec::new(),
    }
}

pub(super) fn sample_from_segments(
    node_id: NodeId,
    block_index: Option<usize>,
    location_kind: SampleLocationKind,
    count: usize,
    rules: Vec<SmartRule>,
    segments: Vec<DiffSegment>,
) -> TypographyDiffSample {
    let segments = compact_segments(segments, SAMPLE_CONTEXT_CHARS);
    let mut before = String::new();
    let mut after = String::new();
    for s in &segments {
        before.push_str(&s.text);
        after.push_str(s.after.as_deref().unwrap_or(&s.text));
    }
    TypographyDiffSample {
        node_id,
        block_index,
        location_kind,
        before,
        after,
        count,
        rules,
        segments,
    }
}

/// Characters of unchanged text kept on each side of a change in a sample.
const SAMPLE_CONTEXT_CHARS: usize = 48;

/// Keeps every change (with its `ordinal`, `plain_start`, `plain_end`, and `marks`) and trims
/// unchanged runs around them to about `context` characters on word boundaries.
fn compact_segments(segments: Vec<DiffSegment>, context: usize) -> Vec<DiffSegment> {
    let first_change = segments.iter().position(|s| s.after.is_some());
    let last_change = segments.iter().rposition(|s| s.after.is_some());
    let (Some(first_change), Some(last_change)) = (first_change, last_change) else {
        return segments;
    };
    let mut out = Vec::with_capacity(segments.len());
    for (i, seg) in segments.into_iter().enumerate() {
        if seg.after.is_some() {
            out.push(seg);
            continue;
        }
        let chars: Vec<char> = seg.text.chars().collect();
        if i < first_change {
            out.push(same_segment(tail_on_word(&chars, context)));
        } else if i > last_change {
            out.push(same_segment(head_on_word(&chars, context)));
        } else if chars.len() > context * 3 {
            let head = head_on_word(&chars, context);
            let tail = tail_on_word(&chars, context);
            out.push(same_segment(format!(
                "{} {}",
                head.trim_end(),
                tail.trim_start().trim_start_matches('…').trim_start()
            )));
        } else {
            out.push(same_segment(seg.text));
        }
    }
    out
}

/// The last ~`n` characters of `chars`, starting on a word boundary, prefixed `…` when cut.
fn tail_on_word(chars: &[char], n: usize) -> String {
    if chars.len() <= n + n / 2 {
        return chars.iter().collect();
    }
    let mut start = chars.len() - n;
    if !chars[start - 1].is_whitespace()
        && let Some(ws) = chars[start..].iter().position(|c| c.is_whitespace())
    {
        start += ws + 1;
    }
    let mut s = String::from("… ");
    s.extend(&chars[start.min(chars.len())..]);
    s
}

/// The first ~`n` characters of `chars`, ending on a word boundary, suffixed `…` when cut.
fn head_on_word(chars: &[char], n: usize) -> String {
    if chars.len() <= n + n / 2 {
        return chars.iter().collect();
    }
    let mut end = n;
    if !chars[end].is_whitespace()
        && let Some(ws) = chars[..end].iter().rposition(|c| c.is_whitespace())
    {
        end = ws;
    }
    let mut s: String = chars[..end].iter().collect();
    s.push_str(" …");
    s
}

/// Top-level image text trims the caption. Its editable leaf and nested
/// blockquote text retain the original padding, including space-only edits.
pub(super) struct CaptionTrim {
    leading: usize,
    start: usize,
    end: usize,
}

impl CaptionTrim {
    pub(super) fn for_text(text: &str, prefix: usize) -> Option<Self> {
        let visible = text.trim();
        if visible.len() == text.len() {
            return None;
        }
        let leading = text[..text.len() - text.trim_start().len()]
            .encode_utf16()
            .count();
        let start = prefix + leading;
        Some(Self {
            leading,
            start,
            end: start + visible.encode_utf16().count(),
        })
    }

    pub(super) fn align(&self, segments: &mut [DiffSegment]) {
        for segment in segments {
            for pos in [&mut segment.plain_start, &mut segment.plain_end]
                .into_iter()
                .flatten()
            {
                *pos = (*pos).clamp(self.start, self.end) - self.leading;
            }
        }
    }
}

/// Splits plain string `text` into unchanged runs and selected matches, tracking UTF-16 offsets,
/// `ordinal`s, and `DiffMark`s.
fn replace_string_segments(
    text: &str,
    finder: &Finder,
    node_id: NodeId,
    block_index: Option<usize>,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
) -> Vec<DiffSegment> {
    let mut utf16_at: Vec<usize> = Vec::with_capacity(text.len() + 1);
    let mut acc = 0usize;
    utf16_at.push(0);
    for ch in text.chars() {
        acc += ch.len_utf16();
        utf16_at.push(acc);
    }

    let mut out = Vec::new();
    let mut pos = 0usize;
    for hit in finder.find(text) {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if !filter.allows(node_id, block_index, ord) {
            continue;
        }
        push_same_seg(&mut out, &text[pos..hit.byte_start]);
        let u_start = utf16_at[hit.start];
        let u_end = utf16_at[hit.end];
        out.push(DiffSegment {
            text: text[hit.byte_start..hit.byte_end].to_string(),
            after: Some(finder.replacement(text, hit).into_owned()),
            rule: None,
            ordinal: Some(ord),
            plain_start: Some(plain_utf16_base + u_start),
            plain_end: Some(plain_utf16_base + u_end),
            marks: vec![DiffMark {
                leaf: Vec::new(),
                start: u_start,
                end: u_end,
                after: None,
            }],
        });
        pos = hit.byte_end;
    }
    push_same_seg(&mut out, &text[pos..]);
    out
}

fn push_same_seg(out: &mut Vec<DiffSegment>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.after.is_none() => last.text.push_str(text),
        _ => out.push(same_segment(text.to_string())),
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
    let finder = &Finder::new(find, replace, opts)?;
    let filter = SelectionFilter::new(opts.skip.as_deref(), opts.only.as_deref())?;

    let expanded_scope: Option<HashSet<NodeId>> = match scope {
        Some(ids) => Some(work.expand_node_ids(ids)?.into_iter().collect()),
        None => None,
    };

    let mut captions = CaptionScope::new(
        work,
        image_overrides,
        expanded_scope.as_ref(),
        &filter,
        opts.caption_placements,
    );
    let mut handled_overrides = captions.seen.clone();

    let mut growth = EditGrowth::default();
    validate_replace_limits(
        &work.tree,
        expanded_scope.as_ref(),
        image_overrides,
        &mut captions,
        finder,
        opts,
        &filter,
        &mut growth,
    )?;
    growth.bytes += captions.placement_bytes(image_overrides)?;
    budget.check(work, growth)?;

    let mut report = ReplaceReport {
        preceding_match_nodes: None,
        dry_run,
        replacements: 0,
        affected_nodes: Vec::new(),
        by_node: Vec::new(),
        samples_total: 0,
        samples: Vec::new(),
        state_version: 0,
    };
    let mut cursor = SampleCursor::new(opts.samples);

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
        handled_overrides: &mut HashSet<AssetId>,
        finder: &Finder,
        opts: &ReplaceOptions,
        filter: &SelectionFilter,
        dry_run: bool,
        cursor: &mut SampleCursor,
        report: &mut ReplaceReport,
    ) -> usize {
        let mut subtree_sum = 0usize;
        for node in nodes {
            if opts.samples.node_id == Some(node.id) {
                report.preceding_match_nodes = Some(report.affected_nodes.len());
            }
            let is_container = !node.children.is_empty();
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            let mut own_count = 0usize;
            let title_before = node.title.clone();

            if in_scope && filter.allows_node(node.id) {
                if opts.include_titles {
                    let hits =
                        selected_in_string(&node.title, finder, node.id, None, filter, &mut 0usize);
                    let tc = hits.len();
                    if tc > 0 {
                        if cursor.wants(node.id, None) {
                            let mut ord = 0usize;
                            let segs = replace_string_segments(
                                &node.title,
                                finder,
                                node.id,
                                None,
                                filter,
                                &mut ord,
                                0,
                            );
                            report.samples.push(sample_from_segments(
                                node.id,
                                None,
                                SampleLocationKind::Title,
                                tc,
                                Vec::new(),
                                segs,
                            ));
                        }
                        cursor.count(node.id, None);
                        if !dry_run {
                            node.title = finder.replaced(&node.title, &hits);
                        }
                        own_count += tc;
                    }
                }

                for bidx in 0..node.blocks.len() {
                    if masked_paired_image_at(node.id, &[], &node.blocks, bidx, image_overrides)
                        .is_some()
                    {
                        continue;
                    }
                    // Test/count immutably first so dry-runs and no-ops do zero Block::clone().
                    let mut newly_handled: Vec<AssetId> = Vec::new();
                    let mut count_ord = 0usize;
                    let bc = count_selected_in_block(
                        &node.blocks[bidx],
                        image_overrides,
                        handled_overrides,
                        &mut newly_handled,
                        finder,
                        opts,
                        node.id,
                        bidx,
                        &[bidx],
                        filter,
                        &mut count_ord,
                    );
                    if bc == 0 {
                        continue;
                    }
                    let loc_kind = sample_location_kind_for_block(
                        node.id,
                        bidx,
                        &node.blocks[bidx],
                        image_overrides,
                    );
                    let want_sample = cursor.wants(node.id, Some(bidx));
                    if want_sample || !dry_run {
                        for id in &newly_handled {
                            handled_overrides.remove(id);
                        }
                    }
                    if want_sample {
                        let mut seg_ord = 0usize;
                        let segs = replace_block_segments(
                            &node.blocks[bidx],
                            image_overrides,
                            handled_overrides,
                            finder,
                            opts,
                            node.id,
                            bidx,
                            filter,
                            &mut seg_ord,
                            0,
                        );
                        report.samples.push(sample_from_segments(
                            node.id,
                            Some(bidx),
                            loc_kind,
                            bc,
                            Vec::new(),
                            segs,
                        ));
                    }
                    cursor.count(node.id, Some(bidx));
                    if !dry_run {
                        let mut apply_ord = 0usize;
                        replace_selected_in_block(
                            &mut node.blocks[bidx],
                            image_overrides,
                            handled_overrides,
                            finder,
                            opts,
                            node.id,
                            bidx,
                            &[bidx],
                            filter,
                            &mut apply_ord,
                        );
                    } else if want_sample {
                        for id in newly_handled {
                            handled_overrides.insert(id);
                        }
                    }
                    own_count += bc;
                }
            }

            if own_count > 0 {
                report.replacements += own_count;
                report.affected_nodes.push(node.id);
            }

            // O(N) placeholder for container sums in reading order (before children).
            let slot_idx = report.by_node.len();
            report.by_node.push(NodeMatchCount {
                node_id: node.id,
                title: title_before,
                count: own_count,
                is_container,
                own_count: is_container.then_some(own_count),
            });

            let children_sum = walk(
                &mut node.children,
                scope,
                image_overrides,
                handled_overrides,
                finder,
                opts,
                filter,
                dry_run,
                cursor,
                report,
            );
            let node_total = own_count + children_sum;
            report.by_node[slot_idx].count = node_total;
            subtree_sum += node_total;
        }
        subtree_sum
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        image_overrides,
        &mut handled_overrides,
        finder,
        opts,
        &filter,
        dry_run,
        &mut cursor,
        &mut report,
    );
    if !dry_run {
        captions.commit(image_overrides);
    }
    report.by_node.retain(|n| n.count > 0);
    report.samples_total = cursor.seen;

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn validate_replace_limits(
    nodes: &[LiteraryNode],
    scope: Option<&HashSet<NodeId>>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    checked: &mut CaptionScope,
    finder: &Finder,
    opts: &ReplaceOptions,
    filter: &SelectionFilter,
    growth: &mut EditGrowth,
) -> Result<(), EditError> {
    #[allow(clippy::too_many_arguments)]
    fn check_single_block(
        node_id: NodeId,
        bidx: usize,
        path: &[usize],
        block: &Block,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        checked: &mut CaptionScope,
        finder: &Finder,
        opts: &ReplaceOptions,
        filter: &SelectionFilter,
        ord: &mut usize,
        growth: &mut EditGrowth,
    ) -> Result<(), EditError> {
        match block {
            Block::Image {
                asset_id, caption, ..
            } => {
                let occ_key = ImageSpec::occurrence_key_path(node_id, path);
                match active_image_caption(
                    asset_id,
                    &occ_key,
                    caption.as_deref(),
                    image_overrides,
                    &checked.seen,
                ) {
                    active @ (ActiveImageCaption::OccurrenceOverride(ov)
                    | ActiveImageCaption::Override(ov)
                    | ActiveImageCaption::Source(ov)) => {
                        let shared = matches!(active, ActiveImageCaption::Override(_));
                        if shared && !opts.caption_placements {
                            checked.seen.insert(asset_id.clone());
                        }
                        let hits = selected_in_string(ov, finder, node_id, Some(bidx), filter, ord);
                        let candidate = finder.try_replaced(ov, &hits)?;
                        if hits.is_empty() {
                            if shared && opts.caption_placements {
                                checked.record(asset_id, occ_key, ov, candidate);
                            }
                            return Ok(());
                        }
                        if matches!(active, ActiveImageCaption::Source(_)) {
                            if candidate.contains('\0')
                                || candidate.chars().count() > ov.chars().count()
                            {
                                let field = format!("image caption on image '{}'", asset_id.0);
                                validate_text_field(&candidate, &field, MAX_IMAGE_CAPTION_CHARS)?;
                            }
                        } else {
                            let field = format!("caption_override on image '{}'", asset_id.0);
                            validate_text_field(&candidate, &field, MAX_IMAGE_CAPTION_CHARS)?;
                        }
                        if shared && opts.caption_placements {
                            checked.record(asset_id, occ_key, ov, candidate);
                        } else if shared && checked.split(asset_id) {
                            growth.bytes += checked.copy_bytes(
                                asset_id,
                                &image_overrides[asset_id],
                                &candidate,
                            )?;
                        } else {
                            growth.text(ov, &candidate);
                        }
                    }
                    ActiveImageCaption::Hidden | ActiveImageCaption::None => {}
                }
            }
            Block::BlockQuote(children) => {
                for (ci, child) in children.iter().enumerate() {
                    if masked_paired_image_at(node_id, path, children, ci, image_overrides)
                        .is_some()
                    {
                        continue;
                    }
                    let mut child_path = Vec::with_capacity(path.len() + 1);
                    child_path.extend_from_slice(path);
                    child_path.push(ci);
                    check_single_block(
                        node_id,
                        bidx,
                        &child_path,
                        child,
                        image_overrides,
                        checked,
                        finder,
                        opts,
                        filter,
                        ord,
                        growth,
                    )?;
                }
            }
            Block::Paragraph { content, .. }
            | Block::Heading { content, .. }
            | Block::Preformatted { content, .. } => {
                check_inlines(
                    std::iter::once(content),
                    matches!(block, Block::Preformatted { .. }),
                    finder,
                    node_id,
                    bidx,
                    filter,
                    ord,
                    growth,
                )?;
            }
            Block::List { items, .. } => check_inlines(
                items.iter(),
                false,
                finder,
                node_id,
                bidx,
                filter,
                ord,
                growth,
            )?,
            Block::Table { headers, rows } => check_inlines(
                headers.iter().chain(rows.iter().flatten()),
                false,
                finder,
                node_id,
                bidx,
                filter,
                ord,
                growth,
            )?,
            Block::SceneBreak => {}
        }
        Ok(())
    }

    for node in nodes {
        if scope.map(|s| s.contains(&node.id)).unwrap_or(true) && filter.allows_node(node.id) {
            if opts.include_titles {
                let hits =
                    selected_in_string(&node.title, finder, node.id, None, filter, &mut 0usize);
                if !hits.is_empty() {
                    let cand = finder.try_replaced(&node.title, &hits)?;
                    if cand.trim().is_empty() {
                        return Err(format!(
                            "replacement would leave title on node {} empty",
                            node.id.0
                        )
                        .into());
                    }
                    let orig_chars = node.title.chars().count();
                    let cand_chars = cand.chars().count();
                    if cand.contains('\0')
                        || (cand_chars > MAX_PAGE_TITLE_CHARS && cand_chars > orig_chars)
                    {
                        let field = format!("title on node {}", node.id.0);
                        validate_text_field(&cand, &field, MAX_PAGE_TITLE_CHARS)?;
                    }
                    growth.text(&node.title, &cand);
                    if !node.children.is_empty() {
                        growth.titles.insert(node.id, cand);
                    }
                }
            }
            for (bidx, block) in node.blocks.iter().enumerate() {
                if masked_paired_image_at(node.id, &[], &node.blocks, bidx, image_overrides)
                    .is_none()
                {
                    check_single_block(
                        node.id,
                        bidx,
                        &[bidx],
                        block,
                        image_overrides,
                        checked,
                        finder,
                        opts,
                        filter,
                        &mut 0,
                        growth,
                    )?;
                }
            }
        }
        validate_replace_limits(
            &node.children,
            scope,
            image_overrides,
            checked,
            finder,
            opts,
            filter,
            growth,
        )?;
    }
    Ok(())
}

/// Measure the actual edit, including case-folded matches, removed markup,
/// line breaks becoming text, and normalized preformatted content. Only one
/// changed inline run needs scratch space at a time.
#[allow(clippy::too_many_arguments)]
fn check_inlines<'a>(
    runs: impl Iterator<Item = &'a Vec<Inline>> + Clone,
    preformatted: bool,
    finder: &Finder,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ord: &mut usize,
    growth: &mut EditGrowth,
) -> Result<(), EditError> {
    let mut delta = 0i64;
    for run in runs.clone() {
        let Some(plan) = selected_inline_edits(run, finder, node_id, bidx, filter, ord) else {
            continue;
        };
        if !preformatted
            && let Some((find, replace)) = finder.exact_literal()
            && !replace.is_empty()
            && matches!(run.as_slice(), [Inline::Text(_)])
        {
            let matches = plan.hits().count() as i64;
            delta += matches * (escaped_text_bytes(replace) - escaped_text_bytes(find));
            growth.bytes += matches * (json_bytes(replace) - json_bytes(find));
        } else {
            // Bound the scratch allocation before expanding repeated matches.
            let inserted = finder.most_inserted(plan.hits());
            let removed: i64 = plan
                .hits()
                .map(|hit| (hit.byte_end - hit.byte_start) as i64)
                .sum();
            if inserted - removed > finder.scratch_limit() {
                let before: i64 = runs.clone().map(|r| markup_bytes(r)).sum();
                if inserted > before {
                    super::markup::check_markup_size(inserted)?;
                }
            }
            let mut candidate = run.clone();
            apply_inline_edits(&mut candidate, finder, &plan);
            if preformatted {
                candidate = crate::model::normalize_preformatted(candidate);
            }
            delta += markup_bytes(&candidate) - markup_bytes(run);
            growth.bytes += json_bytes(&candidate) - json_bytes(run);
        }
    }
    check_markup_growth(runs, delta)?;
    Ok(())
}

const SENTINEL_LEAF: u32 = u32::MAX;

/// Ownership metadata for one Unicode scalar in a flattened inline run.
/// Keeps leaf AST paths in a per-scope table (`FlattenedScope.leaf_paths`) indexed by `leaf_id`
/// so `CharOwner` is `Copy` and avoids per-character `Vec` cloning.
#[derive(Clone, Copy)]
struct CharOwner {
    leaf_id: u32,
    byte_start: usize,
    byte_end: usize,
    /// UTF-16 start/end offset within this inline leaf (`0..1` for `LineBreak`).
    leaf_utf16_start: usize,
    leaf_utf16_end: usize,
    /// UTF-16 start/end offset within the full block plain text.
    plain_utf16_start: usize,
    plain_utf16_end: usize,
    is_linebreak: bool,
}

/// One discovered match inside an inline sequence (outer prose `scope_idx == 0` or a nested
/// footnote `scope_idx >= 1`).
struct InlineMatch {
    scope_idx: usize,
    hit: Hit,
    plain_utf16_start: usize,
    plain_utf16_end: usize,
}

#[derive(Default)]
struct FlattenedScope {
    flat: String,
    owners: Vec<CharOwner>,
    leaf_paths: Vec<Vec<usize>>,
}

impl FlattenedScope {
    /// The text a search reads, without the notes at either end, so that `^` and `$` hold at the
    /// first and last characters a reader sees. Hits count from its start.
    fn searched(&self) -> &str {
        self.flat.trim_matches(NOTE_MARK)
    }

    fn owners_of(&self, hit: Hit) -> &[CharOwner] {
        let notes = self.flat.len() - self.flat.trim_start_matches(NOTE_MARK).len();
        &self.owners[notes + hit.start..notes + hit.end]
    }
}

/// Fast pre-check so non-matching blocks skip flattening and char-owner allocation completely.
fn run_may_match(inlines: &[Inline], finder: &Finder) -> bool {
    fn holds_note(inlines: &[Inline]) -> bool {
        inlines.iter().any(|inline| match inline {
            Inline::Footnote(_) => true,
            Inline::Emphasis(children) | Inline::Strong(children) => holds_note(children),
            _ => false,
        })
    }
    match inlines {
        [] => false,
        [Inline::Text(s)] => finder.may_match(s),
        // Plain text writes a note out in brackets, and a pattern could match or miss those.
        _ if finder.is_pattern() && holds_note(inlines) => true,
        _ => finder.may_match(&super::plain_text_of_inlines(inlines)),
    }
}

/// Flattens `inlines` into `scopes` where `scopes[0]` is outer prose and `scopes[1..]` are all
/// nested `Inline::Footnote` scopes in pre-order (including footnotes nested inside footnotes),
/// tracking exact AST leaf paths and UTF-16 offsets matching `Inline::plain_text()`.
fn flatten_inlines_with_paths(inlines: &[Inline], plain_utf16_base: usize) -> Vec<FlattenedScope> {
    let mut scopes: Vec<FlattenedScope> = vec![FlattenedScope::default()];
    let mut plain_pos = plain_utf16_base;
    let mut path_buf: Vec<usize> = Vec::new();

    fn walk_inlines(
        inlines: &[Inline],
        scope_idx: usize,
        scopes: &mut Vec<FlattenedScope>,
        plain_pos: &mut usize,
        path_buf: &mut Vec<usize>,
    ) {
        for (idx, inline) in inlines.iter().enumerate() {
            path_buf.push(idx);
            match inline {
                Inline::Text(s)
                | Inline::Superscript(s)
                | Inline::Subscript(s)
                | Inline::Ruby { base: s, .. } => {
                    let target = &mut scopes[scope_idx];
                    let id = target.leaf_paths.len() as u32;
                    target.leaf_paths.push(path_buf.clone());
                    let mut leaf_u16 = 0usize;
                    for (b_idx, ch) in s.char_indices() {
                        let u16_len = ch.len_utf16();
                        let p_start = *plain_pos;
                        *plain_pos += u16_len;
                        target.flat.push(ch);
                        target.owners.push(CharOwner {
                            leaf_id: id,
                            byte_start: b_idx,
                            byte_end: b_idx + ch.len_utf8(),
                            leaf_utf16_start: leaf_u16,
                            leaf_utf16_end: leaf_u16 + u16_len,
                            plain_utf16_start: p_start,
                            plain_utf16_end: *plain_pos,
                            is_linebreak: false,
                        });
                        leaf_u16 += u16_len;
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    walk_inlines(children, scope_idx, scopes, plain_pos, path_buf);
                }
                Inline::LineBreak => {
                    let target = &mut scopes[scope_idx];
                    let id = target.leaf_paths.len() as u32;
                    target.leaf_paths.push(path_buf.clone());
                    let p_start = *plain_pos;
                    *plain_pos += 1;
                    target.flat.push(' ');
                    target.owners.push(CharOwner {
                        leaf_id: id,
                        byte_start: 0,
                        byte_end: 0,
                        leaf_utf16_start: 0,
                        leaf_utf16_end: 1,
                        plain_utf16_start: p_start,
                        plain_utf16_end: *plain_pos,
                        is_linebreak: true,
                    });
                }
                Inline::Footnote(children) => {
                    // Sentinel prevents enclosing matches from bridging across an embedded footnote.
                    let sentinel_pos = *plain_pos;
                    let target = &mut scopes[scope_idx];
                    target.flat.push(NOTE_MARK);
                    target.owners.push(CharOwner {
                        leaf_id: SENTINEL_LEAF,
                        byte_start: 0,
                        byte_end: 0,
                        leaf_utf16_start: 0,
                        leaf_utf16_end: 0,
                        plain_utf16_start: sentinel_pos,
                        plain_utf16_end: sentinel_pos,
                        is_linebreak: false,
                    });
                    *plain_pos += 2; // " ["
                    let child_slot = scopes.len();
                    scopes.push(FlattenedScope::default());
                    walk_inlines(children, child_slot, scopes, plain_pos, path_buf);
                    *plain_pos += 1; // "]"
                }
            }
            path_buf.pop();
        }
    }

    walk_inlines(inlines, 0, &mut scopes, &mut plain_pos, &mut path_buf);
    scopes
}

/// The characters of a match grouped by the leaf that holds them, in order.
fn leaf_groups(owners: &[CharOwner]) -> impl Iterator<Item = &[CharOwner]> {
    owners.chunk_by(|a, b| a.leaf_id == b.leaf_id)
}

/// What each leaf under a match becomes, in the order of [`leaf_groups`]. The first leaf takes the
/// whole of `after` and the rest empty. With `keeps_text`, only the characters that change move, so
/// text a pattern puts back keeps its formatting, ruby and line breaks.
fn leaf_parts(owners: &[CharOwner], matched: &str, after: &str, keeps_text: bool) -> Vec<String> {
    let mut leaf_at = Vec::with_capacity(owners.len());
    let mut leaves = 0;
    for group in leaf_groups(owners) {
        leaf_at.extend(std::iter::repeat_n(leaves, group.len()));
        leaves += 1;
    }
    let mut parts = vec![String::new(); leaves];
    if !keeps_text || leaves == 1 {
        parts[0].push_str(after);
        return parts;
    }
    let old: Vec<char> = matched.chars().collect();
    let new: Vec<char> = after.chars().collect();
    let mut kept = 0;
    for hunk in compute_diff_hunks(&old, &new) {
        for at in kept..hunk.old_start {
            parts[leaf_at[at]].push(old[at]);
        }
        // Inserted text joins the character before it. A line break has no text to join.
        let joins_previous = hunk.old_start == hunk.old_end
            && hunk.old_start > 0
            && (hunk.old_start == old.len() || !owners[hunk.old_start - 1].is_linebreak);
        let at = hunk.old_start - usize::from(joins_previous);
        parts[leaf_at[at]].push_str(&hunk.replacement);
        kept = hunk.old_end;
    }
    for at in kept..old.len() {
        parts[leaf_at[at]].push(old[at]);
    }
    parts
}

fn marks_for_match(scope: &FlattenedScope, owners: &[CharOwner]) -> Vec<DiffMark> {
    leaf_groups(owners)
        .map(|group| DiffMark {
            leaf: scope.leaf_paths[group[0].leaf_id as usize].clone(),
            start: group[0].leaf_utf16_start,
            end: group[group.len() - 1].leaf_utf16_end,
            after: None,
        })
        .collect()
}

fn find_inline_matches_in_reading_order(
    inlines: &[Inline],
    finder: &Finder,
    plain_utf16_base: usize,
) -> (Vec<FlattenedScope>, Vec<InlineMatch>) {
    let scopes = flatten_inlines_with_paths(inlines, plain_utf16_base);
    let mut all_matches: Vec<InlineMatch> = Vec::new();

    for (scope_idx, scope) in scopes.iter().enumerate() {
        for hit in finder.find(scope.searched()) {
            let owners = scope.owners_of(hit);
            if owners.iter().any(|o| o.leaf_id == SENTINEL_LEAF) {
                continue;
            }
            all_matches.push(InlineMatch {
                scope_idx,
                hit,
                plain_utf16_start: owners[0].plain_utf16_start,
                plain_utf16_end: owners[owners.len() - 1].plain_utf16_end,
            });
        }
    }

    // Strict reading order so `ordinal` agrees 100% between sample segments and apply.
    all_matches.sort_by_key(|m| (m.plain_utf16_start, m.plain_utf16_end));
    (scopes, all_matches)
}

fn count_selected_in_inlines(
    inlines: &[Inline],
    finder: &Finder,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    if !run_may_match(inlines, finder) {
        return 0;
    }
    let (_, matches) = find_inline_matches_in_reading_order(inlines, finder, 0);
    let mut count = 0usize;
    for _ in matches {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if filter.allows(node_id, Some(bidx), ord) {
            count += 1;
        }
    }
    count
}

fn replace_inlines_segments(
    inlines: &[Inline],
    finder: &Finder,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
) -> (Vec<DiffSegment>, usize) {
    let plain = super::plain_text_of_inlines(inlines);
    let plain_len_u16 = plain.encode_utf16().count();
    if !run_may_match(inlines, finder) {
        let out = if plain.is_empty() {
            Vec::new()
        } else {
            vec![same_segment(plain)]
        };
        return (out, plain_utf16_base + plain_len_u16);
    }
    let (scopes, matches) = find_inline_matches_in_reading_order(inlines, finder, plain_utf16_base);

    let mut out = Vec::new();
    // Map UTF-16 offset relative to `plain_utf16_base` -> byte offset in `plain`.
    let mut u16_to_byte: Vec<(usize, usize)> = Vec::with_capacity(plain.len() + 1);
    let mut u16_acc = 0usize;
    for (b_idx, ch) in plain.char_indices() {
        u16_to_byte.push((u16_acc, b_idx));
        u16_acc += ch.len_utf16();
    }
    u16_to_byte.push((u16_acc, plain.len()));
    let byte_for_u16 = |target: usize| -> usize {
        u16_to_byte
            .binary_search_by_key(&target, |&(u, _)| u)
            .map_or_else(
                |ins| u16_to_byte.get(ins).map_or(plain.len(), |&(_, b)| b),
                |idx| u16_to_byte[idx].1,
            )
    };

    let mut cur_u16 = 0usize;
    for m in matches {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if !filter.allows(node_id, Some(bidx), ord) {
            continue;
        }
        let rel_start = m.plain_utf16_start.saturating_sub(plain_utf16_base);
        let rel_end = m.plain_utf16_end.saturating_sub(plain_utf16_base);
        if rel_start > cur_u16 {
            let bs = byte_for_u16(cur_u16);
            let be = byte_for_u16(rel_start);
            push_same_seg(&mut out, &plain[bs..be]);
        }
        let scope = &scopes[m.scope_idx];
        let owners = scope.owners_of(m.hit);
        let matched = &scope.searched()[m.hit.byte_start..m.hit.byte_end];
        let after = finder.replacement(scope.searched(), m.hit).into_owned();
        let mut marks = marks_for_match(scope, owners);
        if finder.is_pattern() && (marks.len() > 1 || owners[0].is_linebreak) {
            let parts = leaf_parts(owners, matched, &after, true);
            for (mark, part) in marks.iter_mut().zip(parts) {
                mark.after = Some(part);
            }
        }
        out.push(DiffSegment {
            text: matched.to_string(),
            after: Some(after),
            rule: None,
            ordinal: Some(ord),
            plain_start: Some(m.plain_utf16_start),
            plain_end: Some(m.plain_utf16_end),
            marks,
        });
        cur_u16 = rel_end;
    }
    if cur_u16 < plain_len_u16 {
        let bs = byte_for_u16(cur_u16);
        push_same_seg(&mut out, &plain[bs..]);
    }
    (out, plain_utf16_base + plain_len_u16)
}

#[allow(clippy::too_many_arguments)]
fn replace_block_segments(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    finder: &Finder,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
) -> Vec<DiffSegment> {
    replace_block_segments_inner(
        block,
        image_overrides,
        handled_overrides,
        finder,
        opts,
        node_id,
        bidx,
        &[bidx],
        filter,
        ordinal_cursor,
        plain_utf16_base,
        false,
    )
}

/// Carry the route through the enclosing block without changing full-block text offsets.
fn append_segments(out: &mut Vec<DiffSegment>, segments: Vec<DiffSegment>, path: &[usize]) {
    for mut segment in segments {
        if segment.after.is_none() {
            push_same_seg(out, &segment.text);
            continue;
        }
        for mark in &mut segment.marks {
            mark.leaf.extend_from_slice(path);
            mark.leaf.rotate_right(path.len());
        }
        out.push(segment);
    }
}

#[allow(clippy::too_many_arguments)]
fn replace_block_segments_inner(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    finder: &Finder,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    path: &[usize],
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
    in_blockquote: bool,
) -> Vec<DiffSegment> {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => {
            replace_inlines_segments(
                content,
                finder,
                node_id,
                bidx,
                filter,
                ordinal_cursor,
                plain_utf16_base,
            )
            .0
        }
        Block::List {
            ordered,
            items,
            start,
            list_style,
        } => {
            let mut out = Vec::new();
            let mut pos = plain_utf16_base;
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    push_same_seg(&mut out, "\n");
                    pos += 1;
                }
                let prefix = Block::list_item_prefix(*ordered, *start, *list_style, idx);
                pos += prefix.encode_utf16().count();
                push_same_seg(&mut out, &prefix);
                let (segs, next_pos) = replace_inlines_segments(
                    item,
                    finder,
                    node_id,
                    bidx,
                    filter,
                    ordinal_cursor,
                    pos,
                );
                append_segments(&mut out, segs, &[idx]);
                pos = next_pos;
            }
            out
        }
        Block::Table { headers, rows } => {
            let mut out = Vec::new();
            let mut pos = plain_utf16_base;
            let emit_row = |row: usize,
                            cells: &[Vec<Inline>],
                            ord_cur: &mut usize,
                            out: &mut Vec<DiffSegment>,
                            pos: &mut usize| {
                for (ci, cell) in cells.iter().enumerate() {
                    if ci > 0 {
                        push_same_seg(out, " | ");
                        *pos += 3;
                    }
                    let (segs, next_pos) = replace_inlines_segments(
                        cell, finder, node_id, bidx, filter, ord_cur, *pos,
                    );
                    append_segments(out, segs, &[row, ci]);
                    *pos = next_pos;
                }
            };
            if !headers.is_empty() {
                emit_row(0, headers, ordinal_cursor, &mut out, &mut pos);
                if !rows.is_empty() {
                    push_same_seg(&mut out, "\n");
                    pos += 1;
                }
            }
            for (ri, row) in rows.iter().enumerate() {
                if ri > 0 {
                    push_same_seg(&mut out, "\n");
                    pos += 1;
                }
                emit_row(ri + 1, row, ordinal_cursor, &mut out, &mut pos);
            }
            out
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let header = format!("[Image: {}]", asset_id.0);
            let mut pos = plain_utf16_base + header.encode_utf16().count();
            let mut out = vec![same_segment(header)];
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            match active_image_caption(
                asset_id,
                &occ_key,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            ) {
                ActiveImageCaption::OccurrenceOverride(ov)
                | ActiveImageCaption::Override(ov)
                | ActiveImageCaption::Source(ov) => {
                    push_same_seg(&mut out, ": ");
                    pos += 2;
                    let mut segments = replace_string_segments(
                        ov,
                        finder,
                        node_id,
                        Some(bidx),
                        filter,
                        ordinal_cursor,
                        pos,
                    );
                    if !in_blockquote && let Some(trim) = CaptionTrim::for_text(ov, pos) {
                        trim.align(&mut segments);
                    }
                    append_segments(&mut out, segments, &[]);
                }
                ActiveImageCaption::Hidden | ActiveImageCaption::None => {
                    return vec![same_segment(super::image_review_text(
                        image_overrides,
                        asset_id,
                        &occ_key,
                        caption.as_deref(),
                        alt,
                    ))];
                }
            }
            out
        }
        Block::BlockQuote(children) => {
            let mut out = Vec::new();
            let mut local_handled: Vec<AssetId> = Vec::new();
            let mut emitted_any = false;
            let mut pos = plain_utf16_base;
            for (idx, child) in children.iter().enumerate() {
                if idx > 0 {
                    pos += 1;
                }
                let mut child_path = Vec::with_capacity(path.len() + 1);
                child_path.extend_from_slice(path);
                child_path.push(idx);
                let child_plain_len =
                    super::quote_text(node_id, &mut child_path, child, image_overrides)
                        .encode_utf16()
                        .count();
                if masked_paired_image_at(node_id, path, children, idx, image_overrides).is_some() {
                    pos += child_plain_len;
                    continue;
                }
                if emitted_any {
                    push_same_seg(&mut out, "\n");
                }
                if matches!(child, Block::SceneBreak) {
                    push_same_seg(&mut out, "* * *");
                    pos += child_plain_len;
                    emitted_any = true;
                    continue;
                }
                let child_segs = replace_block_segments_inner(
                    child,
                    image_overrides,
                    handled_overrides,
                    finder,
                    opts,
                    node_id,
                    bidx,
                    &child_path,
                    filter,
                    ordinal_cursor,
                    pos,
                    true,
                );
                pos += child_plain_len;
                append_segments(&mut out, child_segs, &[idx]);
                if !opts.caption_placements {
                    mark_image_overrides_seen(
                        node_id,
                        &child_path,
                        child,
                        image_overrides,
                        handled_overrides,
                        &mut local_handled,
                    );
                }
                emitted_any = true;
            }
            for id in local_handled {
                handled_overrides.remove(&id);
            }
            out
        }
        Block::SceneBreak => Vec::new(),
    }
}

fn mark_image_overrides_seen(
    node_id: NodeId,
    path: &[usize],
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    seen: &mut HashSet<AssetId>,
    inserted: &mut Vec<AssetId>,
) {
    match block {
        Block::Image { asset_id, .. } => {
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            if matches!(
                image_caption_state(image_overrides, asset_id, &occ_key),
                ImageCaptionState::Override(_)
            ) && seen.insert(asset_id.clone())
            {
                inserted.push(asset_id.clone());
            }
        }
        Block::BlockQuote(children) => {
            for (ci, child) in children.iter().enumerate() {
                let mut next_path = Vec::with_capacity(path.len() + 1);
                next_path.extend_from_slice(path);
                next_path.push(ci);
                mark_image_overrides_seen(
                    node_id,
                    &next_path,
                    child,
                    image_overrides,
                    seen,
                    inserted,
                );
            }
        }
        _ => {}
    }
}

/// Zero-clone read-only counter for dry-run and no-op find/replace scans.
#[allow(clippy::too_many_arguments)]
fn count_selected_in_block(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    newly_handled: &mut Vec<AssetId>,
    finder: &Finder,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    path: &[usize],
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => {
            count_selected_in_inlines(content, finder, node_id, bidx, filter, ordinal_cursor)
        }
        Block::BlockQuote(blocks) => {
            let mut total = 0;
            for (idx, child) in blocks.iter().enumerate() {
                if masked_paired_image_at(node_id, path, blocks, idx, image_overrides).is_some() {
                    continue;
                }
                let mut child_path = Vec::with_capacity(path.len() + 1);
                child_path.extend_from_slice(path);
                child_path.push(idx);
                total += count_selected_in_block(
                    child,
                    image_overrides,
                    handled_overrides,
                    newly_handled,
                    finder,
                    opts,
                    node_id,
                    bidx,
                    &child_path,
                    filter,
                    ordinal_cursor,
                );
            }
            total
        }
        Block::List { items, .. } => items
            .iter()
            .map(|item| {
                count_selected_in_inlines(item, finder, node_id, bidx, filter, ordinal_cursor)
            })
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total +=
                    count_selected_in_inlines(cell, finder, node_id, bidx, filter, ordinal_cursor);
            }
            for row in rows {
                for cell in row {
                    total += count_selected_in_inlines(
                        cell,
                        finder,
                        node_id,
                        bidx,
                        filter,
                        ordinal_cursor,
                    );
                }
            }
            total
        }
        Block::Image {
            asset_id, caption, ..
        } => {
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            let text = match active_image_caption(
                asset_id,
                &occ_key,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            ) {
                ActiveImageCaption::OccurrenceOverride(ov) => ov,
                ActiveImageCaption::Override(ov) => {
                    if !opts.caption_placements && handled_overrides.insert(asset_id.clone()) {
                        newly_handled.push(asset_id.clone());
                    }
                    ov
                }
                ActiveImageCaption::Source(src) => src,
                ActiveImageCaption::Hidden | ActiveImageCaption::None => return 0,
            };
            selected_in_string(text, finder, node_id, Some(bidx), filter, ordinal_cursor).len()
        }
        Block::SceneBreak => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn replace_selected_in_block(
    block: &mut Block,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    finder: &Finder,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    path: &[usize],
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    match block {
        Block::Paragraph {
            content: inlines, ..
        }
        | Block::Heading {
            content: inlines, ..
        } => replace_selected_in_inlines(inlines, finder, node_id, bidx, filter, ordinal_cursor),
        Block::Preformatted { content, .. } => {
            let replaced =
                replace_selected_in_inlines(content, finder, node_id, bidx, filter, ordinal_cursor);
            // A replacement may bring tabs or newlines; the block keeps its stored shape.
            if replaced > 0 {
                *content = crate::model::normalize_preformatted(std::mem::take(content));
            }
            replaced
        }
        Block::BlockQuote(blocks) => {
            let mut total = 0;
            for idx in 0..blocks.len() {
                if masked_paired_image_at(node_id, path, blocks, idx, image_overrides).is_some() {
                    continue;
                }
                let mut child_path = Vec::with_capacity(path.len() + 1);
                child_path.extend_from_slice(path);
                child_path.push(idx);
                total += replace_selected_in_block(
                    &mut blocks[idx],
                    image_overrides,
                    handled_overrides,
                    finder,
                    opts,
                    node_id,
                    bidx,
                    &child_path,
                    filter,
                    ordinal_cursor,
                );
            }
            total
        }
        Block::List { items, .. } => items
            .iter_mut()
            .map(|item| {
                replace_selected_in_inlines(item, finder, node_id, bidx, filter, ordinal_cursor)
            })
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total += replace_selected_in_inlines(
                    cell,
                    finder,
                    node_id,
                    bidx,
                    filter,
                    ordinal_cursor,
                );
            }
            for row in rows {
                for cell in row {
                    total += replace_selected_in_inlines(
                        cell,
                        finder,
                        node_id,
                        bidx,
                        filter,
                        ordinal_cursor,
                    );
                }
            }
            total
        }
        Block::Image {
            asset_id, caption, ..
        } => {
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            // Preflight staged the per-placement edits against the original caption.
            // Keep it intact until the last duplicate has consumed its ordinals.
            if opts.caption_placements
                && let ImageCaptionState::Override(text) =
                    image_caption_state(image_overrides, asset_id, &occ_key)
            {
                if text.trim().is_empty() {
                    return 0;
                }
                return selected_in_string(
                    text,
                    finder,
                    node_id,
                    Some(bidx),
                    filter,
                    ordinal_cursor,
                )
                .len();
            }
            let text = match resolve_editable_image_caption(
                asset_id,
                &occ_key,
                caption,
                image_overrides,
                handled_overrides,
            ) {
                EditableImageCaption::Skip => return 0,
                EditableImageCaption::Override(text) | EditableImageCaption::Source(text) => text,
            };
            let hits =
                selected_in_string(text, finder, node_id, Some(bidx), filter, ordinal_cursor);
            *text = finder.replaced(text, &hits);
            hits.len()
        }
        Block::SceneBreak => 0,
    }
}

/// Replaces selected matches across an inline sequence (including phrases crossing
/// `Emphasis`/`Strong` boundaries or `LineBreak`s, and nested `Footnote`s) in reading order.
fn replace_selected_in_inlines(
    inlines: &mut Vec<Inline>,
    finder: &Finder,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    let Some(plan) = selected_inline_edits(inlines, finder, node_id, bidx, filter, ordinal_cursor)
    else {
        return 0;
    };
    apply_inline_edits(inlines, finder, &plan);
    plan.hits().count()
}

struct InlineEdits {
    scopes: Vec<FlattenedScope>,
    /// The selected matches of each scope.
    scope_hits: Vec<Vec<Hit>>,
}

impl InlineEdits {
    fn hits(&self) -> impl Iterator<Item = Hit> {
        self.scope_hits.iter().flatten().copied()
    }
}

fn selected_inline_edits(
    inlines: &[Inline],
    finder: &Finder,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> Option<InlineEdits> {
    if !run_may_match(inlines, finder) {
        return None;
    }
    let (scopes, all_matches) = find_inline_matches_in_reading_order(inlines, finder, 0);
    let mut scope_hits = vec![Vec::new(); scopes.len()];
    let mut selected = false;
    for m in all_matches {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if filter.allows(node_id, Some(bidx), ord) {
            selected = true;
            scope_hits[m.scope_idx].push(m.hit);
        }
    }
    selected.then_some(InlineEdits { scopes, scope_hits })
}

fn apply_inline_edits(inlines: &mut Vec<Inline>, finder: &Finder, plan: &InlineEdits) {
    let InlineEdits { scopes, scope_hits } = plan;
    type LeafTextEdits = Vec<Vec<(usize, usize, String)>>;
    type ScopeEditPlan = (LeafTextEdits, Vec<Option<String>>);

    fn build_scope_edits(scope: &FlattenedScope, hits: &[Hit], finder: &Finder) -> ScopeEditPlan {
        let leaf_count = scope.leaf_paths.len();
        let mut text_edits: LeafTextEdits = vec![Vec::new(); leaf_count];
        let mut lb_edits: Vec<Option<String>> = vec![None; leaf_count];
        let text = scope.searched();
        for &hit in hits {
            let owners = scope.owners_of(hit);
            let matched = &text[hit.byte_start..hit.byte_end];
            let after = finder.replacement(text, hit);
            let parts = leaf_parts(owners, matched, &after, finder.is_pattern());
            let mut rest = matched.chars();
            for (group, part) in leaf_groups(owners).zip(parts) {
                let was: String = rest.by_ref().take(group.len()).collect();
                // A pattern can put a line break's space back, which is no edit to the break.
                if finder.is_pattern() && part == was {
                    continue;
                }
                let (first, last) = (group[0], group[group.len() - 1]);
                if first.is_linebreak {
                    lb_edits[first.leaf_id as usize] = Some(part);
                } else {
                    let edit = (first.byte_start, last.byte_end, part);
                    text_edits[first.leaf_id as usize].push(edit);
                }
            }
        }
        (text_edits, lb_edits)
    }

    fn apply_edits(
        inlines: &mut Vec<Inline>,
        text_edits: &[Vec<(usize, usize, String)>],
        lb_edits: &[Option<String>],
        cursor: &mut usize,
    ) {
        let mut i = 0;
        while i < inlines.len() {
            match &mut inlines[i] {
                Inline::Text(s)
                | Inline::Superscript(s)
                | Inline::Subscript(s)
                | Inline::Ruby { base: s, .. } => {
                    let id = *cursor;
                    *cursor += 1;
                    if !text_edits[id].is_empty() {
                        let mut out = String::with_capacity(s.len());
                        let mut pos = 0;
                        for (bs, be, repl) in &text_edits[id] {
                            out.push_str(&s[pos..*bs]);
                            out.push_str(repl);
                            pos = *be;
                        }
                        out.push_str(&s[pos..]);
                        *s = out;
                    }
                    if s.is_empty() {
                        inlines.remove(i);
                        continue;
                    }
                    i += 1;
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    apply_edits(children, text_edits, lb_edits, cursor);
                    if children.is_empty() {
                        inlines.remove(i);
                        continue;
                    }
                    i += 1;
                }
                Inline::LineBreak => {
                    let id = *cursor;
                    *cursor += 1;
                    if let Some(ref repl) = lb_edits[id] {
                        if repl.is_empty() {
                            inlines.remove(i);
                            continue;
                        }
                        inlines[i] = Inline::Text(repl.clone());
                    }
                    i += 1;
                }
                Inline::Footnote(_) => {
                    i += 1;
                }
            }
        }
    }

    // Apply nested footnote edits deepest-first (consuming `fn_cursor` in pre-order to match
    // `flatten_inlines_with_paths`) before enclosing edits remove or shift empty siblings.
    fn apply_footnote_edits(
        inlines: &mut [Inline],
        plan: &InlineEdits,
        finder: &Finder,
        fn_cursor: &mut usize,
    ) {
        for inline in inlines {
            match inline {
                Inline::Footnote(children) => {
                    let slot = *fn_cursor;
                    *fn_cursor += 1;
                    apply_footnote_edits(children, plan, finder, fn_cursor);
                    if !plan.scope_hits[slot].is_empty() {
                        let (te, le) =
                            build_scope_edits(&plan.scopes[slot], &plan.scope_hits[slot], finder);
                        let mut cur = 0usize;
                        apply_edits(children, &te, &le, &mut cur);
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    apply_footnote_edits(children, plan, finder, fn_cursor);
                }
                _ => {}
            }
        }
    }

    if scope_hits.iter().skip(1).any(|hits| !hits.is_empty()) {
        let mut fn_cursor = 1usize;
        apply_footnote_edits(inlines, plan, finder, &mut fn_cursor);
    }
    if !scope_hits[0].is_empty() {
        let (text_edits, lb_edits) = build_scope_edits(&scopes[0], &scope_hits[0], finder);
        let mut cursor = 0usize;
        apply_edits(inlines, &text_edits, &lb_edits, &mut cursor);
    }
}

/// The matches of a title or caption that `filter` lets through.
fn selected_in_string(
    s: &str,
    finder: &Finder,
    node_id: NodeId,
    block_index: Option<usize>,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> Vec<Hit> {
    let mut hits = finder.find(s);
    hits.retain(|_| {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        filter.allows(node_id, block_index, ord)
    });
    hits
}

#[cfg(test)]
pub(super) fn replace_in_string(
    s: &mut String,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> usize {
    let finder = Finder::new(find, replace, opts).expect("valid search");
    let hits = finder.find(s);
    *s = finder.replaced(s, &hits);
    hits.len()
}

#[cfg(test)]
pub(super) fn replace_in_block(
    block: &mut Block,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    handled_override_assets: &mut std::collections::HashSet<AssetId>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> usize {
    let finder = &Finder::new(find, replace, opts).expect("valid search");
    let filter = SelectionFilter::new(None, None).expect("empty filter");
    let mut ord = 0usize;
    if dry_run {
        let mut temp_overrides = image_overrides.clone();
        let mut temp_handled = handled_override_assets.clone();
        let mut clone = block.clone();
        replace_selected_in_block(
            &mut clone,
            &mut temp_overrides,
            &mut temp_handled,
            finder,
            opts,
            NodeId(1),
            0,
            &[0],
            &filter,
            &mut ord,
        )
    } else {
        replace_selected_in_block(
            block,
            image_overrides,
            handled_override_assets,
            finder,
            opts,
            NodeId(1),
            0,
            &[0],
            &filter,
            &mut ord,
        )
    }
}
