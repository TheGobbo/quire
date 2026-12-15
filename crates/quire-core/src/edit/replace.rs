use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::bounds::{MAX_FIND_REPLACE_CHARS, MAX_PAGE_TITLE_CHARS};
use crate::model::{
    AssetId, Block, ImageSpec, Inline, LiteraryNode, MAX_IMAGE_CAPTION_CHARS, NodeId, Work,
    validate_text_field,
};

use super::markup::MAX_MARKUP_BYTES;
use super::scoped_captions::CaptionScope;
use super::smarten::SmartRule;
use super::{
    ActiveImageCaption, EditableImageCaption, ImageCaptionState, active_image_caption,
    image_caption_state, masked_paired_image_at, resolve_editable_image_caption,
};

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
    #[cfg_attr(feature = "schemars", schemars(description = "Block (null: title)."))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    /// 0-based index of this change among all unfiltered changes in the item (`DiffSegment.ordinal`).
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "0-based change ordinal.")
    )]
    pub ordinal: usize,
}

/// Exact position of a change inside an inline AST leaf or plain string.
///
/// Offsets are UTF-16 code-unit indices (matching JavaScript `String.slice`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DiffMark {
    /// Index path into the block's inline AST (`inlines[i0]...`). Empty for titles/captions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaf: Vec<usize>,
    pub start: usize,
    pub end: usize,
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
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Inclusive start block index.")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_start: Option<usize>,
    /// Optional exclusive ending block index filter.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Exclusive end block index.")
    )]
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
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub samples: SampleWindow,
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

/// Splits plain string `text` into unchanged runs and selected matches, tracking UTF-16 offsets,
/// `ordinal`s, and `DiffMark`s. `trim_lead_utf16` and `trimmed_len_utf16` align `plain_start` /
/// `plain_end` when `ReadableBlock.text` displays a trimmed view (such as image captions).
#[allow(clippy::too_many_arguments)]
fn replace_string_segments(
    text: &str,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    block_index: Option<usize>,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
    trim_lead_utf16: usize,
    trimmed_len_utf16: Option<usize>,
) -> Vec<DiffSegment> {
    let chars: Vec<char> = text.chars().collect();
    let mut utf16_at: Vec<usize> = Vec::with_capacity(chars.len() + 1);
    let mut acc = 0usize;
    utf16_at.push(0);
    for &ch in &chars {
        acc += ch.len_utf16();
        utf16_at.push(acc);
    }

    let mut out = Vec::new();
    let mut pos = 0usize;
    for (start, end) in find_match_char_ranges(text, find, opts.case_sensitive, opts.whole_word) {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if !filter.allows(node_id, block_index, ord) {
            continue;
        }
        if start > pos {
            push_same_seg(&mut out, &chars[pos..start].iter().collect::<String>());
        }
        let u_start = utf16_at[start];
        let u_end = utf16_at[end];
        let max_rel = trimmed_len_utf16.unwrap_or(acc);
        let p_start = plain_utf16_base + u_start.saturating_sub(trim_lead_utf16).min(max_rel);
        let p_end = plain_utf16_base + u_end.saturating_sub(trim_lead_utf16).min(max_rel);
        out.push(DiffSegment {
            text: chars[start..end].iter().collect(),
            after: Some(replace.to_string()),
            rule: None,
            ordinal: Some(ord),
            plain_start: Some(p_start),
            plain_end: Some(p_end),
            marks: vec![DiffMark {
                leaf: Vec::new(),
                start: u_start,
                end: u_end,
            }],
        });
        pos = end;
    }
    if pos < chars.len() {
        push_same_seg(&mut out, &chars[pos..].iter().collect::<String>());
    }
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
/// sums, and zero-clone dry-runs.
pub fn replace_text(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> Result<ReplaceReport, String> {
    replace_text_with_archive_overhead(
        work,
        image_overrides,
        scope,
        find,
        replace,
        opts,
        dry_run,
        0,
    )
}

/// Internal variant allowing `QuireSession` to include referenced custom assets and embedded fonts
/// alongside `work.assets` when enforcing the whole-project archive size guard.
#[allow(clippy::too_many_arguments)]
pub(crate) fn replace_text_with_archive_overhead(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
    extra_archive_bytes: usize,
) -> Result<ReplaceReport, String> {
    if find.is_empty() {
        return Err("find string must not be empty".into());
    }
    let find_chars = find.chars().count();
    if find_chars > MAX_FIND_REPLACE_CHARS {
        return Err(format!(
            "find text exceeds maximum length of {MAX_FIND_REPLACE_CHARS} characters (got {find_chars})"
        ));
    }
    let replace_chars = replace.chars().count();
    if replace_chars > MAX_FIND_REPLACE_CHARS {
        return Err(format!(
            "replace text exceeds maximum length of {MAX_FIND_REPLACE_CHARS} characters (got {replace_chars})"
        ));
    }
    if replace.contains('\0') {
        return Err("replace text must not contain NUL bytes".into());
    }

    let filter = SelectionFilter::new(opts.skip.as_deref(), opts.only.as_deref())?;

    let expanded_scope: Option<HashSet<NodeId>> = match scope {
        Some(ids) => Some(work.expand_node_ids(ids)?.into_iter().collect()),
        None => None,
    };

    let mut captions = CaptionScope::new(work, image_overrides, expanded_scope.as_ref(), &filter);
    let mut handled_overrides = captions.seen.clone();

    // Validate caption, title, per-block byte limits, and whole-project archive growth up front
    // on BOTH dry-run and apply so preview and apply agree and reject atomically without partial
    // edits.
    {
        let min_match_bytes = if opts.case_sensitive || find.is_ascii() {
            find.len()
        } else {
            1
        };
        let manifest_delta_per_match =
            json_escaped_str_len(replace).saturating_sub(min_match_bytes);
        let mut growth_budget = if manifest_delta_per_match > 0 || captions.has_splits() {
            Some(ArchiveGrowthGuard::new(
                work,
                image_overrides,
                extra_archive_bytes,
                manifest_delta_per_match,
            ))
        } else {
            None
        };
        validate_replace_limits(
            &work.tree,
            expanded_scope.as_ref(),
            image_overrides,
            &mut captions,
            find,
            replace,
            opts,
            &filter,
            growth_budget.as_mut(),
        )?;
    }

    let mut report = ReplaceReport {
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
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        filter: &SelectionFilter,
        dry_run: bool,
        cursor: &mut SampleCursor,
        report: &mut ReplaceReport,
    ) -> usize {
        let mut subtree_sum = 0usize;
        for node in nodes {
            let is_container = !node.children.is_empty();
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            let mut own_count = 0usize;
            let title_before = node.title.clone();

            if in_scope && filter.allows_node(node.id) {
                if opts.include_titles {
                    let tc = count_selected_in_string(
                        &node.title,
                        find,
                        opts,
                        node.id,
                        None,
                        filter,
                        &mut 0usize,
                    );
                    if tc > 0 {
                        if cursor.wants(node.id, None) {
                            let mut ord = 0usize;
                            let segs = replace_string_segments(
                                &node.title,
                                find,
                                replace,
                                opts,
                                node.id,
                                None,
                                filter,
                                &mut ord,
                                0,
                                0,
                                None,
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
                            replace_selected_in_string(
                                &mut node.title,
                                find,
                                replace,
                                opts,
                                node.id,
                                None,
                                filter,
                                &mut 0usize,
                            );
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
                        find,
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
                            find,
                            replace,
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
                            find,
                            replace,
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
                find,
                replace,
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
        find,
        replace,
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

pub(super) struct ArchiveGrowthGuard {
    projected_manifest_bytes: usize,
    limit: usize,
    limit_is_total: bool,
    delta_per_match: usize,
}

impl ArchiveGrowthGuard {
    pub(super) fn new(
        work: &Work,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        extra_archive_bytes: usize,
        delta_per_match: usize,
    ) -> Self {
        let binary_bytes = work
            .assets
            .total_bytes()
            .saturating_add(extra_archive_bytes);
        let remaining_total = crate::policy::MAX_ARCHIVE_TOTAL_BYTES.saturating_sub(binary_bytes);
        Self {
            projected_manifest_bytes: estimate_manifest_bytes(&work.tree, image_overrides),
            limit: crate::policy::MAX_ARCHIVE_ENTRY_BYTES.min(remaining_total),
            limit_is_total: remaining_total < crate::policy::MAX_ARCHIVE_ENTRY_BYTES,
            delta_per_match,
        }
    }

    pub(super) fn charge_copies(&mut self, keys: &[String], text: &str) -> Result<(), String> {
        let bytes = json_escaped_str_len(text);
        for key in keys {
            self.charge_bytes(16 + json_escaped_str_len(key) + bytes)?;
        }
        Ok(())
    }

    fn charge_matches(&mut self, matches: usize) -> Result<(), String> {
        if matches == 0 || self.delta_per_match == 0 {
            return Ok(());
        }
        self.charge_bytes(matches.saturating_mul(self.delta_per_match))
    }

    fn charge_bytes(&mut self, bytes: usize) -> Result<(), String> {
        self.projected_manifest_bytes = self.projected_manifest_bytes.saturating_add(bytes);
        if self.projected_manifest_bytes > self.limit {
            let cap_mib = if self.limit_is_total {
                crate::policy::MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024)
            } else {
                crate::policy::MAX_ARCHIVE_ENTRY_BYTES / (1024 * 1024)
            };
            return Err(format!(
                "replacement would grow the project past the {cap_mib} MiB project archive limit"
            ));
        }
        Ok(())
    }
}

fn json_escaped_str_len(s: &str) -> usize {
    let mut len = s.len();
    for b in s.bytes() {
        match b {
            b'"' | b'\\' | b'\x08' | b'\x0C' | b'\n' | b'\r' | b'\t' => len += 1,
            0x00..=0x1F => len += 5,
            _ => {}
        }
    }
    len
}

fn estimate_inlines_json_bytes(inlines: &[Inline]) -> usize {
    let mut total = 2usize;
    for inline in inlines {
        total = total.saturating_add(match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                12usize.saturating_add(json_escaped_str_len(s))
            }
            Inline::Ruby { base, annotation } => 32usize
                .saturating_add(json_escaped_str_len(base))
                .saturating_add(json_escaped_str_len(annotation)),
            Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
                16usize.saturating_add(estimate_inlines_json_bytes(ch))
            }
            Inline::LineBreak => 12,
        });
    }
    total
}

fn estimate_block_json_bytes(block: &Block) -> usize {
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            48usize.saturating_add(estimate_inlines_json_bytes(content))
        }
        Block::Preformatted { content, language } => 48usize
            .saturating_add(estimate_inlines_json_bytes(content))
            .saturating_add(language.as_deref().map_or(0, json_escaped_str_len)),
        Block::SceneBreak => 24,
        Block::BlockQuote(children) => children.iter().fold(32usize, |acc, child| {
            acc.saturating_add(estimate_block_json_bytes(child))
        }),
        Block::List { items, .. } => items.iter().fold(48usize, |acc, item| {
            acc.saturating_add(estimate_inlines_json_bytes(item))
        }),
        Block::Table { headers, rows } => {
            let hdr = headers.iter().fold(48usize, |acc, cell| {
                acc.saturating_add(estimate_inlines_json_bytes(cell))
            });
            rows.iter().fold(hdr, |acc, row| {
                row.iter().fold(acc.saturating_add(4), |r_acc, cell| {
                    r_acc.saturating_add(estimate_inlines_json_bytes(cell))
                })
            })
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => 48usize
            .saturating_add(json_escaped_str_len(&asset_id.0))
            .saturating_add(json_escaped_str_len(alt))
            .saturating_add(caption.as_deref().map_or(0, json_escaped_str_len)),
    }
}

fn estimate_nodes_json_bytes(nodes: &[LiteraryNode]) -> usize {
    let mut total = 2usize;
    for node in nodes {
        total = total
            .saturating_add(64)
            .saturating_add(json_escaped_str_len(&node.title))
            .saturating_add(node.blocks.iter().fold(0usize, |acc, b| {
                acc.saturating_add(estimate_block_json_bytes(b))
            }))
            .saturating_add(estimate_nodes_json_bytes(&node.children));
    }
    total
}

fn estimate_manifest_bytes(
    nodes: &[LiteraryNode],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> usize {
    let mut total = 4_096usize.saturating_add(estimate_nodes_json_bytes(nodes));
    for (id, spec) in image_overrides {
        total = total
            .saturating_add(64)
            .saturating_add(json_escaped_str_len(&id.0))
            .saturating_add(
                spec.caption_override
                    .as_deref()
                    .map_or(0, json_escaped_str_len),
            );
        for (k, v) in &spec.occurrence_caption_overrides {
            total = total
                .saturating_add(16)
                .saturating_add(json_escaped_str_len(k))
                .saturating_add(json_escaped_str_len(v));
        }
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn validate_replace_limits(
    nodes: &[LiteraryNode],
    scope: Option<&HashSet<NodeId>>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    checked: &mut CaptionScope,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    filter: &SelectionFilter,
    mut growth_guard: Option<&mut ArchiveGrowthGuard>,
) -> Result<(), String> {
    let find_bytes = find.len();
    let replace_bytes = replace.len();
    let grows_bytes = replace_bytes > find_bytes;

    #[allow(clippy::too_many_arguments)]
    fn check_blocks(
        node_id: NodeId,
        blocks: &[Block],
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        checked: &mut CaptionScope,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        filter: &SelectionFilter,
        grows_bytes: bool,
        mut growth_guard: Option<&mut ArchiveGrowthGuard>,
    ) -> Result<(), String> {
        for (bidx, block) in blocks.iter().enumerate() {
            if masked_paired_image_at(node_id, &[], blocks, bidx, image_overrides).is_some() {
                continue;
            }
            let mut ord = 0usize;
            check_single_block(
                node_id,
                bidx,
                &[bidx],
                block,
                image_overrides,
                checked,
                find,
                replace,
                opts,
                filter,
                &mut ord,
                grows_bytes,
                false,
                growth_guard.as_deref_mut(),
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn check_single_block(
        node_id: NodeId,
        bidx: usize,
        path: &[usize],
        block: &Block,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        checked: &mut CaptionScope,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        filter: &SelectionFilter,
        ord: &mut usize,
        grows_bytes: bool,
        must_advance_ord: bool,
        mut growth_guard: Option<&mut ArchiveGrowthGuard>,
    ) -> Result<(), String> {
        let track_growth = growth_guard.is_some();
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
                    ActiveImageCaption::OccurrenceOverride(ov) => {
                        let mut cand = ov.to_string();
                        let matches = replace_selected_in_string(
                            &mut cand,
                            find,
                            replace,
                            opts,
                            node_id,
                            Some(bidx),
                            filter,
                            ord,
                        );
                        if matches > 0 {
                            let field = format!("caption_override on image '{}'", asset_id.0);
                            validate_text_field(&cand, &field, MAX_IMAGE_CAPTION_CHARS)?;
                            if let Some(guard) = growth_guard.as_deref_mut() {
                                guard.charge_matches(matches)?;
                            }
                        }
                    }
                    ActiveImageCaption::Override(ov) => {
                        checked.seen.insert(asset_id.clone());
                        let mut cand = ov.to_string();
                        let matches = replace_selected_in_string(
                            &mut cand,
                            find,
                            replace,
                            opts,
                            node_id,
                            Some(bidx),
                            filter,
                            ord,
                        );
                        if matches > 0 {
                            let field = format!("caption_override on image '{}'", asset_id.0);
                            validate_text_field(&cand, &field, MAX_IMAGE_CAPTION_CHARS)?;
                            let keys = checked.check(asset_id)?;
                            if let Some(guard) = growth_guard.as_deref_mut() {
                                if keys.is_empty() {
                                    guard.charge_matches(matches)?;
                                } else {
                                    guard.charge_copies(keys, &cand)?;
                                }
                            }
                        }
                    }
                    ActiveImageCaption::Source(src) => {
                        let mut cand = src.to_string();
                        let matches = replace_selected_in_string(
                            &mut cand,
                            find,
                            replace,
                            opts,
                            node_id,
                            Some(bidx),
                            filter,
                            ord,
                        );
                        if matches > 0 {
                            let src_chars = src.chars().count();
                            let cand_chars = cand.chars().count();
                            if cand.contains('\0')
                                || (cand_chars > MAX_IMAGE_CAPTION_CHARS && cand_chars > src_chars)
                            {
                                let field = format!("image caption on image '{}'", asset_id.0);
                                validate_text_field(&cand, &field, MAX_IMAGE_CAPTION_CHARS)?;
                            }
                            if let Some(guard) = growth_guard.as_deref_mut() {
                                guard.charge_matches(matches)?;
                            }
                        }
                    }
                    ActiveImageCaption::Hidden | ActiveImageCaption::None => {}
                }
            }
            Block::BlockQuote(children) => {
                // Keep ordinals synchronized across paragraphs and nested image captions even when
                // `grows_bytes == false` so `skip`/`only` targets the exact same caption ordinals.
                let advance_children =
                    must_advance_ord || children.iter().any(Block::contains_image);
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
                        find,
                        replace,
                        opts,
                        filter,
                        ord,
                        grows_bytes,
                        advance_children,
                        growth_guard.as_deref_mut(),
                    )?;
                }
            }
            Block::Paragraph { content, .. }
            | Block::Heading { content, .. }
            | Block::Preformatted { content, .. } => {
                if grows_bytes || track_growth || must_advance_ord {
                    let matches =
                        count_selected_in_inlines(content, find, opts, node_id, bidx, filter, ord);
                    if grows_bytes && matches > 0 {
                        let delta = replace.len() - find.len();
                        let base_bytes = super::markup::format_inlines_markup(content).len();
                        let projected = base_bytes.saturating_add(matches.saturating_mul(delta));
                        if projected > MAX_MARKUP_BYTES {
                            return Err(format!(
                                "replacement in node {} block {bidx} would exceed the {} KiB block limit",
                                node_id.0,
                                MAX_MARKUP_BYTES / 1024
                            ));
                        }
                    }
                    if let Some(guard) = growth_guard.as_deref_mut() {
                        guard.charge_matches(matches)?;
                    }
                }
            }
            Block::List { items, .. } => {
                if grows_bytes || track_growth || must_advance_ord {
                    let mut total_matches = 0usize;
                    let mut base_bytes = 0usize;
                    for item in items {
                        total_matches +=
                            count_selected_in_inlines(item, find, opts, node_id, bidx, filter, ord);
                        if grows_bytes {
                            base_bytes = base_bytes
                                .saturating_add(super::markup::format_inlines_markup(item).len());
                        }
                    }
                    if grows_bytes && total_matches > 0 {
                        let delta = replace.len() - find.len();
                        if base_bytes.saturating_add(total_matches.saturating_mul(delta))
                            > MAX_MARKUP_BYTES
                        {
                            return Err(format!(
                                "replacement in node {} block {bidx} would exceed the {} KiB block limit",
                                node_id.0,
                                MAX_MARKUP_BYTES / 1024
                            ));
                        }
                    }
                    if let Some(guard) = growth_guard {
                        guard.charge_matches(total_matches)?;
                    }
                }
            }
            Block::Table { headers, rows } => {
                if grows_bytes || track_growth || must_advance_ord {
                    let mut total_matches = 0usize;
                    let mut base_bytes = 0usize;
                    for cell in headers {
                        total_matches +=
                            count_selected_in_inlines(cell, find, opts, node_id, bidx, filter, ord);
                        if grows_bytes {
                            base_bytes = base_bytes
                                .saturating_add(super::markup::format_inlines_markup(cell).len());
                        }
                    }
                    for row in rows {
                        for cell in row {
                            total_matches += count_selected_in_inlines(
                                cell, find, opts, node_id, bidx, filter, ord,
                            );
                            if grows_bytes {
                                base_bytes = base_bytes.saturating_add(
                                    super::markup::format_inlines_markup(cell).len(),
                                );
                            }
                        }
                    }
                    if grows_bytes && total_matches > 0 {
                        let delta = replace.len() - find.len();
                        if base_bytes.saturating_add(total_matches.saturating_mul(delta))
                            > MAX_MARKUP_BYTES
                        {
                            return Err(format!(
                                "replacement in node {} block {bidx} would exceed the {} KiB block limit",
                                node_id.0,
                                MAX_MARKUP_BYTES / 1024
                            ));
                        }
                    }
                    if let Some(guard) = growth_guard {
                        guard.charge_matches(total_matches)?;
                    }
                }
            }
            Block::SceneBreak => {}
        }
        Ok(())
    }

    for node in nodes {
        if scope.map(|s| s.contains(&node.id)).unwrap_or(true) && filter.allows_node(node.id) {
            if opts.include_titles {
                let mut cand = node.title.clone();
                let matches = replace_selected_in_string(
                    &mut cand,
                    find,
                    replace,
                    opts,
                    node.id,
                    None,
                    filter,
                    &mut 0usize,
                );
                if matches > 0 {
                    if cand.trim().is_empty() {
                        return Err(format!(
                            "replacement would leave title on node {} empty",
                            node.id.0
                        ));
                    }
                    let orig_chars = node.title.chars().count();
                    let cand_chars = cand.chars().count();
                    if cand.contains('\0')
                        || (cand_chars > MAX_PAGE_TITLE_CHARS && cand_chars > orig_chars)
                    {
                        let field = format!("title on node {}", node.id.0);
                        validate_text_field(&cand, &field, MAX_PAGE_TITLE_CHARS)?;
                    }
                    if let Some(guard) = growth_guard.as_deref_mut() {
                        guard.charge_matches(matches)?;
                    }
                }
            }
            check_blocks(
                node.id,
                &node.blocks,
                image_overrides,
                checked,
                find,
                replace,
                opts,
                filter,
                grows_bytes,
                growth_guard.as_deref_mut(),
            )?;
        }
        validate_replace_limits(
            &node.children,
            scope,
            image_overrides,
            checked,
            find,
            replace,
            opts,
            filter,
            growth_guard.as_deref_mut(),
        )?;
    }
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
#[derive(Clone)]
struct InlineMatch {
    scope_idx: usize,
    c_start: usize,
    c_end: usize,
    plain_utf16_start: usize,
    plain_utf16_end: usize,
    matched_text: String,
    marks: Vec<DiffMark>,
}

#[derive(Default)]
struct FlattenedScope {
    flat: String,
    owners: Vec<CharOwner>,
    leaf_paths: Vec<Vec<usize>>,
}

/// Fast pre-check so non-matching blocks skip flattening and char-owner allocation completely.
fn str_may_contain_needle(haystack: &str, find: &str, case_sensitive: bool) -> bool {
    if find.is_empty() || haystack.is_empty() {
        return false;
    }
    if case_sensitive {
        return haystack.contains(find);
    }
    if haystack.is_ascii() && find.is_ascii() {
        let fb = find.as_bytes();
        let hb = haystack.as_bytes();
        return hb.len() >= fb.len() && hb.windows(fb.len()).any(|w| w.eq_ignore_ascii_case(fb));
    }
    haystack.to_lowercase().contains(&find.to_lowercase())
}

fn inlines_may_contain_needle(inlines: &[Inline], find: &str, case_sensitive: bool) -> bool {
    if find.is_empty() || inlines.is_empty() {
        return false;
    }
    if let [Inline::Text(s)] = inlines {
        return str_may_contain_needle(s, find, case_sensitive);
    }
    let mut plain = String::new();
    for inline in inlines {
        inline.plain_text(&mut plain);
    }
    str_may_contain_needle(&plain, find, case_sensitive)
}

/// Flattens `inlines` into `scopes` where `scopes[0]` is outer prose and `scopes[1..]` are all
/// nested `Inline::Footnote` scopes in pre-order (including footnotes nested inside footnotes),
/// tracking exact AST leaf paths and UTF-16 offsets matching `Inline::plain_text()`.
fn flatten_inlines_with_paths(
    inlines: &[Inline],
    plain_utf16_base: usize,
) -> (Vec<FlattenedScope>, usize) {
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
                    target.flat.push('\u{FFFC}');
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
    (scopes, plain_pos)
}

fn marks_for_match(scope: &FlattenedScope, c_start: usize, c_end: usize) -> Vec<DiffMark> {
    let mut marks: Vec<DiffMark> = Vec::new();
    let mut last_leaf_id: Option<u32> = None;
    for owner in &scope.owners[c_start..c_end] {
        if last_leaf_id == Some(owner.leaf_id)
            && let Some(last) = marks.last_mut()
            && last.end == owner.leaf_utf16_start
        {
            last.end = owner.leaf_utf16_end;
        } else {
            last_leaf_id = Some(owner.leaf_id);
            marks.push(DiffMark {
                leaf: scope.leaf_paths[owner.leaf_id as usize].clone(),
                start: owner.leaf_utf16_start,
                end: owner.leaf_utf16_end,
            });
        }
    }
    marks
}

fn find_inline_matches_in_reading_order(
    inlines: &[Inline],
    find: &str,
    opts: &ReplaceOptions,
    plain_utf16_base: usize,
) -> (Vec<FlattenedScope>, Vec<InlineMatch>, usize) {
    let (scopes, end_plain_pos) = flatten_inlines_with_paths(inlines, plain_utf16_base);
    let mut all_matches: Vec<InlineMatch> = Vec::new();

    for (scope_idx, scope) in scopes.iter().enumerate() {
        let chars: Vec<char> = scope.flat.chars().collect();
        for (c_start, c_end) in
            find_match_char_ranges(&scope.flat, find, opts.case_sensitive, opts.whole_word)
        {
            if c_start >= c_end
                || c_end > scope.owners.len()
                || !scope.owners[c_start..c_end]
                    .iter()
                    .all(|o| o.leaf_id != SENTINEL_LEAF)
            {
                continue;
            }
            let plain_utf16_start = scope.owners[c_start].plain_utf16_start;
            let plain_utf16_end = scope.owners[c_end - 1].plain_utf16_end;
            let matched_text: String = chars[c_start..c_end].iter().collect();
            let marks = marks_for_match(scope, c_start, c_end);
            all_matches.push(InlineMatch {
                scope_idx,
                c_start,
                c_end,
                plain_utf16_start,
                plain_utf16_end,
                matched_text,
                marks,
            });
        }
    }

    // Strict reading order so `ordinal` agrees 100% between sample segments and apply.
    all_matches.sort_by_key(|m| (m.plain_utf16_start, m.plain_utf16_end));
    (scopes, all_matches, end_plain_pos)
}

#[allow(clippy::too_many_arguments)]
fn count_selected_in_inlines(
    inlines: &[Inline],
    find: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    if !inlines_may_contain_needle(inlines, find, opts.case_sensitive) {
        return 0;
    }
    let (_, matches, _) = find_inline_matches_in_reading_order(inlines, find, opts, 0);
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

#[allow(clippy::too_many_arguments)]
fn replace_inlines_segments(
    inlines: &[Inline],
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
    plain_utf16_base: usize,
) -> (Vec<DiffSegment>, usize) {
    let mut plain = String::new();
    for i in inlines {
        i.plain_text(&mut plain);
    }
    let plain_len_u16 = plain.encode_utf16().count();
    if !str_may_contain_needle(&plain, find, opts.case_sensitive) {
        let out = if plain.is_empty() {
            Vec::new()
        } else {
            vec![same_segment(plain)]
        };
        return (out, plain_utf16_base + plain_len_u16);
    }
    let (_, matches, _) =
        find_inline_matches_in_reading_order(inlines, find, opts, plain_utf16_base);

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
        out.push(DiffSegment {
            text: m.matched_text,
            after: Some(replace.to_string()),
            rule: None,
            ordinal: Some(ord),
            plain_start: Some(m.plain_utf16_start),
            plain_end: Some(m.plain_utf16_end),
            marks: m.marks,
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
    find: &str,
    replace: &str,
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
        find,
        replace,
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

#[allow(clippy::too_many_arguments)]
fn replace_block_segments_inner(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    find: &str,
    replace: &str,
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
                find,
                replace,
                opts,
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
                    find,
                    replace,
                    opts,
                    node_id,
                    bidx,
                    filter,
                    ordinal_cursor,
                    pos,
                );
                for seg in segs {
                    if seg.after.is_none() {
                        push_same_seg(&mut out, &seg.text);
                    } else {
                        out.push(seg);
                    }
                }
                pos = next_pos;
            }
            out
        }
        Block::Table { headers, rows } => {
            let mut out = Vec::new();
            let mut pos = plain_utf16_base;
            let emit_row = |cells: &[Vec<Inline>],
                            ord_cur: &mut usize,
                            out: &mut Vec<DiffSegment>,
                            pos: &mut usize| {
                for (ci, cell) in cells.iter().enumerate() {
                    if ci > 0 {
                        push_same_seg(out, " | ");
                        *pos += 3;
                    }
                    let (segs, next_pos) = replace_inlines_segments(
                        cell, find, replace, opts, node_id, bidx, filter, ord_cur, *pos,
                    );
                    for seg in segs {
                        if seg.after.is_none() {
                            push_same_seg(out, &seg.text);
                        } else {
                            out.push(seg);
                        }
                    }
                    *pos = next_pos;
                }
            };
            if !headers.is_empty() {
                emit_row(headers, ordinal_cursor, &mut out, &mut pos);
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
                emit_row(row, ordinal_cursor, &mut out, &mut pos);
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
            let trim_params = |raw: &str| -> (usize, Option<usize>) {
                if in_blockquote {
                    // `Block::plain_text()` inside a BlockQuote does not trim source captions.
                    (0, None)
                } else {
                    let lead_bytes = raw.len() - raw.trim_start().len();
                    let lead_u16 = raw[..lead_bytes].encode_utf16().count();
                    let trimmed_u16 = raw.trim().encode_utf16().count();
                    (lead_u16, Some(trimmed_u16))
                }
            };
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            match active_image_caption(
                asset_id,
                &occ_key,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            ) {
                ActiveImageCaption::Hidden => {}
                ActiveImageCaption::OccurrenceOverride(ov) | ActiveImageCaption::Override(ov) => {
                    push_same_seg(&mut out, ": ");
                    pos += 2;
                    let (lead_u16, trimmed_u16) = trim_params(ov);
                    for seg in replace_string_segments(
                        ov,
                        find,
                        replace,
                        opts,
                        node_id,
                        Some(bidx),
                        filter,
                        ordinal_cursor,
                        pos,
                        lead_u16,
                        trimmed_u16,
                    ) {
                        if seg.after.is_none() {
                            push_same_seg(&mut out, &seg.text);
                        } else {
                            out.push(seg);
                        }
                    }
                }
                ActiveImageCaption::Source(c) => {
                    push_same_seg(&mut out, ": ");
                    pos += 2;
                    let (lead_u16, trimmed_u16) = trim_params(c);
                    for seg in replace_string_segments(
                        c,
                        find,
                        replace,
                        opts,
                        node_id,
                        Some(bidx),
                        filter,
                        ordinal_cursor,
                        pos,
                        lead_u16,
                        trimmed_u16,
                    ) {
                        if seg.after.is_none() {
                            push_same_seg(&mut out, &seg.text);
                        } else {
                            out.push(seg);
                        }
                    }
                }
                ActiveImageCaption::None => {
                    if matches!(
                        image_caption_state(image_overrides, asset_id, &occ_key),
                        ImageCaptionState::Source
                    ) && !alt.is_empty()
                    {
                        push_same_seg(&mut out, &format!(" (alt: {alt})"));
                    }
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
                let child_plain_len = child.plain_text().encode_utf16().count();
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
                let mut child_path = Vec::with_capacity(path.len() + 1);
                child_path.extend_from_slice(path);
                child_path.push(idx);
                let child_segs = replace_block_segments_inner(
                    child,
                    image_overrides,
                    handled_overrides,
                    find,
                    replace,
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
                for seg in child_segs {
                    if seg.after.is_none() {
                        push_same_seg(&mut out, &seg.text);
                    } else {
                        out.push(seg);
                    }
                }
                mark_image_overrides_seen(
                    node_id,
                    &child_path,
                    child,
                    image_overrides,
                    handled_overrides,
                    &mut local_handled,
                );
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
    find: &str,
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
            count_selected_in_inlines(content, find, opts, node_id, bidx, filter, ordinal_cursor)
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
                    find,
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
                count_selected_in_inlines(item, find, opts, node_id, bidx, filter, ordinal_cursor)
            })
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total += count_selected_in_inlines(
                    cell,
                    find,
                    opts,
                    node_id,
                    bidx,
                    filter,
                    ordinal_cursor,
                );
            }
            for row in rows {
                for cell in row {
                    total += count_selected_in_inlines(
                        cell,
                        find,
                        opts,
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
            match active_image_caption(
                asset_id,
                &occ_key,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            ) {
                ActiveImageCaption::OccurrenceOverride(ov) => count_selected_in_string(
                    ov,
                    find,
                    opts,
                    node_id,
                    Some(bidx),
                    filter,
                    ordinal_cursor,
                ),
                ActiveImageCaption::Override(ov) => {
                    if handled_overrides.insert(asset_id.clone()) {
                        newly_handled.push(asset_id.clone());
                    }
                    count_selected_in_string(
                        ov,
                        find,
                        opts,
                        node_id,
                        Some(bidx),
                        filter,
                        ordinal_cursor,
                    )
                }
                ActiveImageCaption::Source(src) => count_selected_in_string(
                    src,
                    find,
                    opts,
                    node_id,
                    Some(bidx),
                    filter,
                    ordinal_cursor,
                ),
                ActiveImageCaption::Hidden | ActiveImageCaption::None => 0,
            }
        }
        Block::SceneBreak => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn replace_selected_in_block(
    block: &mut Block,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    find: &str,
    replace: &str,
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
        } => replace_selected_in_inlines(
            inlines,
            find,
            replace,
            opts,
            node_id,
            bidx,
            filter,
            ordinal_cursor,
        ),
        Block::Preformatted { content, .. } => {
            let replaced = replace_selected_in_inlines(
                content,
                find,
                replace,
                opts,
                node_id,
                bidx,
                filter,
                ordinal_cursor,
            );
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
                    find,
                    replace,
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
                replace_selected_in_inlines(
                    item,
                    find,
                    replace,
                    opts,
                    node_id,
                    bidx,
                    filter,
                    ordinal_cursor,
                )
            })
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total += replace_selected_in_inlines(
                    cell,
                    find,
                    replace,
                    opts,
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
                        find,
                        replace,
                        opts,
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
            match resolve_editable_image_caption(
                asset_id,
                &occ_key,
                caption,
                image_overrides,
                handled_overrides,
            ) {
                EditableImageCaption::Skip => 0,
                EditableImageCaption::Override(ov_mut) => replace_selected_in_string(
                    ov_mut,
                    find,
                    replace,
                    opts,
                    node_id,
                    Some(bidx),
                    filter,
                    ordinal_cursor,
                ),
                EditableImageCaption::Source(c_mut) => replace_selected_in_string(
                    c_mut,
                    find,
                    replace,
                    opts,
                    node_id,
                    Some(bidx),
                    filter,
                    ordinal_cursor,
                ),
            }
        }
        Block::SceneBreak => 0,
    }
}

/// Replaces selected matches across an inline sequence (including phrases crossing
/// `Emphasis`/`Strong` boundaries or `LineBreak`s, and nested `Footnote`s) in reading order.
#[allow(clippy::too_many_arguments)]
fn replace_selected_in_inlines(
    inlines: &mut Vec<Inline>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    bidx: usize,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    if !inlines_may_contain_needle(inlines, find, opts.case_sensitive) {
        return 0;
    }

    let (scopes, all_matches, _) = find_inline_matches_in_reading_order(inlines, find, opts, 0);
    if all_matches.is_empty() {
        return 0;
    }

    let mut scope_ranges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); scopes.len()];
    let mut applied = 0usize;
    for m in all_matches {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if !filter.allows(node_id, Some(bidx), ord) {
            continue;
        }
        applied += 1;
        scope_ranges[m.scope_idx].push((m.c_start, m.c_end));
    }
    if applied == 0 {
        return 0;
    }

    type LeafTextEdits = Vec<Vec<(usize, usize, String)>>;
    type ScopeEditPlan = (LeafTextEdits, Vec<Option<String>>);

    fn build_scope_edits(
        scope: &FlattenedScope,
        ranges: &[(usize, usize)],
        replace: &str,
    ) -> ScopeEditPlan {
        let leaf_count = scope.leaf_paths.len();
        let mut text_edits: LeafTextEdits = vec![Vec::new(); leaf_count];
        let mut lb_edits: Vec<Option<String>> = vec![None; leaf_count];
        for &(c_start, c_end) in ranges {
            if c_start >= c_end || c_end > scope.owners.len() {
                continue;
            }
            let mut placed_replacement = false;
            let mut idx = c_start;
            while idx < c_end {
                let owner = scope.owners[idx];
                let lid = owner.leaf_id as usize;
                if owner.is_linebreak {
                    let repl = if !placed_replacement {
                        placed_replacement = true;
                        replace.to_string()
                    } else {
                        String::new()
                    };
                    lb_edits[lid] = Some(repl);
                    idx += 1;
                } else {
                    let b_start = owner.byte_start;
                    let mut b_end = owner.byte_end;
                    idx += 1;
                    while idx < c_end
                        && !scope.owners[idx].is_linebreak
                        && scope.owners[idx].leaf_id == owner.leaf_id
                    {
                        b_end = scope.owners[idx].byte_end;
                        idx += 1;
                    }
                    let repl = if !placed_replacement {
                        placed_replacement = true;
                        replace.to_string()
                    } else {
                        String::new()
                    };
                    text_edits[lid].push((b_start, b_end, repl));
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
        scopes: &[FlattenedScope],
        scope_ranges: &[Vec<(usize, usize)>],
        replace: &str,
        fn_cursor: &mut usize,
    ) {
        for inline in inlines {
            match inline {
                Inline::Footnote(children) => {
                    let slot = *fn_cursor;
                    *fn_cursor += 1;
                    apply_footnote_edits(children, scopes, scope_ranges, replace, fn_cursor);
                    if !scope_ranges[slot].is_empty() {
                        let (te, le) =
                            build_scope_edits(&scopes[slot], &scope_ranges[slot], replace);
                        let mut cur = 0usize;
                        apply_edits(children, &te, &le, &mut cur);
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    apply_footnote_edits(children, scopes, scope_ranges, replace, fn_cursor);
                }
                _ => {}
            }
        }
    }

    if scope_ranges.iter().skip(1).any(|r| !r.is_empty()) {
        let mut fn_cursor = 1usize;
        apply_footnote_edits(inlines, &scopes, &scope_ranges, replace, &mut fn_cursor);
    }
    if !scope_ranges[0].is_empty() {
        let (text_edits, lb_edits) = build_scope_edits(&scopes[0], &scope_ranges[0], replace);
        let mut cursor = 0usize;
        apply_edits(inlines, &text_edits, &lb_edits, &mut cursor);
    }
    applied
}

/// Returns non-overlapping `(char_start, char_end)` match ranges in `s`, handling Unicode
/// length-changing case folds safely without ever slicing mid-character. With `whole_word`, a
/// match whose edge is a letter or digit must not continue a word on that side.
pub(super) fn find_match_char_ranges(
    s: &str,
    find: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(usize, usize)> {
    if find.is_empty() || s.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = s.chars().collect();
    let on_word_edges = |start: usize, end: usize| {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let starts_ok = !is_word(chars[start]) || start == 0 || !is_word(chars[start - 1]);
        let ends_ok = !is_word(chars[end - 1]) || end == chars.len() || !is_word(chars[end]);
        starts_ok && ends_ok
    };

    let needle: Vec<char> = if case_sensitive {
        find.chars().collect()
    } else {
        find.to_lowercase().chars().collect()
    };
    if needle.is_empty() {
        return Vec::new();
    }
    let mut folded: Vec<char> = Vec::with_capacity(chars.len());
    let mut orig_char_idx: Vec<usize> = Vec::with_capacity(chars.len());
    let mut is_char_start: Vec<bool> = Vec::with_capacity(chars.len());
    let mut is_char_end: Vec<bool> = Vec::with_capacity(chars.len());
    for (ci, &ch) in chars.iter().enumerate() {
        if case_sensitive {
            folded.push(ch);
            orig_char_idx.push(ci);
            is_char_start.push(true);
            is_char_end.push(true);
            continue;
        }
        let lower: Vec<char> = ch.to_lowercase().collect();
        let last_idx = lower.len().saturating_sub(1);
        for (k, lc) in lower.into_iter().enumerate() {
            folded.push(lc);
            orig_char_idx.push(ci);
            is_char_start.push(k == 0);
            is_char_end.push(k == last_idx);
        }
    }

    let nlen = needle.len();
    let mut ranges = Vec::new();
    let mut fi = 0usize;
    while fi + nlen <= folded.len() {
        if is_char_start[fi] && is_char_end[fi + nlen - 1] && folded[fi..fi + nlen] == needle[..] {
            let range = (orig_char_idx[fi], orig_char_idx[fi + nlen - 1] + 1);
            if !whole_word || on_word_edges(range.0, range.1) {
                ranges.push(range);
                fi += nlen;
                continue;
            }
        }
        fi += 1;
    }
    ranges
}

fn count_selected_in_string(
    s: &str,
    find: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    block_index: Option<usize>,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    let ranges = find_match_char_ranges(s, find, opts.case_sensitive, opts.whole_word);
    let mut count = 0usize;
    for _ in ranges {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if filter.allows(node_id, block_index, ord) {
            count += 1;
        }
    }
    count
}

#[allow(clippy::too_many_arguments)]
fn replace_selected_in_string(
    s: &mut String,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    node_id: NodeId,
    block_index: Option<usize>,
    filter: &SelectionFilter,
    ordinal_cursor: &mut usize,
) -> usize {
    let ranges = find_match_char_ranges(s, find, opts.case_sensitive, opts.whole_word);
    if ranges.is_empty() {
        return 0;
    }
    let mut selected: Vec<(usize, usize)> = Vec::new();
    for range in ranges {
        let ord = *ordinal_cursor;
        *ordinal_cursor += 1;
        if filter.allows(node_id, block_index, ord) {
            selected.push(range);
        }
    }
    if selected.is_empty() {
        return 0;
    }
    let byte_at: Vec<usize> = s
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(s.len()))
        .collect();
    let mut out = String::with_capacity(s.len());
    let mut copy_from = 0usize;
    for &(start, end) in &selected {
        out.push_str(&s[copy_from..byte_at[start]]);
        out.push_str(replace);
        copy_from = byte_at[end];
    }
    out.push_str(&s[copy_from..]);
    *s = out;
    selected.len()
}

#[cfg(test)]
pub(super) fn replace_in_string(
    s: &mut String,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> usize {
    let filter = SelectionFilter::new(None, None).expect("empty filter");
    let mut ord = 0usize;
    replace_selected_in_string(
        s,
        find,
        replace,
        opts,
        NodeId(1),
        Some(0),
        &filter,
        &mut ord,
    )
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
            find,
            replace,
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
            find,
            replace,
            opts,
            NodeId(1),
            0,
            &[0],
            &filter,
            &mut ord,
        )
    }
}
