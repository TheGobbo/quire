use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{
    AssetId, Block, ImageSpec, Inline, LiteraryNode, MAX_IMAGE_CAPTION_CHARS, NodeId, Work,
    validate_text_field,
};

use super::smarten::SmartRule;
use super::{
    ActiveImageCaption, EditableImageCaption, ImageCaptionState, active_image_caption,
    image_caption_state, masked_paired_image_at, resolve_editable_image_caption,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceReport {
    pub dry_run: bool,
    /// Every match in scope (titles included when asked), not only the sampled ones.
    pub replacements: usize,
    pub affected_nodes: Vec<NodeId>,
    /// Matches per node, in reading order.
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
}

/// Which changed items a report carries as samples: optionally one node's only, skipping
/// `offset` and keeping at most `limit` (capped at [`MAX_SAMPLE_LIMIT`]).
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
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 200)))]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub limit: usize,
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceOptions {
    pub case_sensitive: bool,
    pub include_titles: bool,
    /// Match only where the find text is not glued to a letter or digit on a word edge.
    pub whole_word: bool,
    pub samples: SampleWindow,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TypographyDiffSample {
    pub node_id: NodeId,
    /// `None` means the node's title; `Some(idx)` means block index `idx`.
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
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
    /// Changed items seen so far that pass the node filter.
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

    /// Whether the next changed item of `node_id` falls inside the window.
    pub(super) fn wants(&self, node_id: NodeId) -> bool {
        self.window.node_id.is_none_or(|n| n == node_id)
            && self.seen >= self.window.offset
            && self.seen < self.window.offset.saturating_add(self.window.limit)
    }

    /// Counts one changed item of `node_id`.
    pub(super) fn count(&mut self, node_id: NodeId) {
        if self.window.node_id.is_none_or(|n| n == node_id) {
            self.seen += 1;
        }
    }
}

pub(super) fn sample_from_segments(
    node_id: NodeId,
    block_index: Option<usize>,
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
        before,
        after,
        count,
        rules,
        segments,
    }
}

/// Characters of unchanged text kept on each side of a change in a sample.
const SAMPLE_CONTEXT_CHARS: usize = 48;

/// Keeps every change and trims the unchanged runs around them to about `context` characters,
/// cut on word boundaries and marked with `…`, so a sample never starts or ends mid-word.
fn compact_segments(segments: Vec<DiffSegment>, context: usize) -> Vec<DiffSegment> {
    let first_change = segments.iter().position(|s| s.after.is_some());
    let last_change = segments.iter().rposition(|s| s.after.is_some());
    let (Some(first_change), Some(last_change)) = (first_change, last_change) else {
        return segments;
    };
    let same = |text: String| DiffSegment {
        text,
        after: None,
        rule: None,
    };
    let mut out = Vec::with_capacity(segments.len());
    for (i, seg) in segments.into_iter().enumerate() {
        if seg.after.is_some() {
            out.push(seg);
            continue;
        }
        let chars: Vec<char> = seg.text.chars().collect();
        if i < first_change {
            out.push(same(tail_on_word(&chars, context)));
        } else if i > last_change {
            out.push(same(head_on_word(&chars, context)));
        } else if chars.len() > context * 3 {
            let head = head_on_word(&chars, context);
            let tail = tail_on_word(&chars, context);
            out.push(same(format!(
                "{} {}",
                head.trim_end(),
                tail.trim_start().trim_start_matches('…').trim_start()
            )));
        } else {
            out.push(same(seg.text));
        }
    }
    out
}

/// The last ~`n` characters of `chars`, starting on a word boundary, prefixed `…` when cut.
fn tail_on_word(chars: &[char], n: usize) -> String {
    // Cutting a word or two off a short run hides more than it saves.
    if chars.len() <= n + n / 2 {
        return chars.iter().collect();
    }
    let mut start = chars.len() - n;
    // Move forward to the start of the next word, unless the cut already sits on a boundary.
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

/// Splits `text` into unchanged runs and the matches of `find`, each becoming `replace`.
fn replace_segments(
    text: &str,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> Vec<DiffSegment> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut pos = 0usize;
    for (start, end) in find_match_char_ranges(text, find, opts.case_sensitive, opts.whole_word) {
        if start > pos {
            out.push(DiffSegment {
                text: chars[pos..start].iter().collect(),
                after: None,
                rule: None,
            });
        }
        out.push(DiffSegment {
            text: chars[start..end].iter().collect(),
            after: Some(replace.to_string()),
            rule: None,
        });
        pos = end;
    }
    if pos < chars.len() {
        out.push(DiffSegment {
            text: chars[pos..].iter().collect(),
            after: None,
            rule: None,
        });
    }
    out
}

/// Deterministic find-and-replace across text blocks, titles, active `caption_override` entries,
/// and source image captions for visible images appearing in scope. Enforces the 500-character
/// image caption limit on both dry-run and apply (allowing non-lengthening replacements on
/// already-over-limit imported source captions).
pub fn replace_text(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> Result<ReplaceReport, String> {
    if find.is_empty() {
        return Err("find string must not be empty".into());
    }

    let expanded_scope: Option<HashSet<NodeId>> = match scope {
        Some(ids) => Some(work.expand_node_ids(ids)?.into_iter().collect()),
        None => None,
    };

    // Validate candidate image caption replacements (`caption_override` AND source `Block::Image`
    // captions) up front on BOTH dry-run and apply so preview and apply agree and a length/control
    // error rejects atomically without partial edits.
    {
        let mut checked: HashSet<AssetId> = HashSet::new();
        validate_caption_replacements(
            &work.tree,
            expanded_scope.as_ref(),
            image_overrides,
            &mut checked,
            find,
            replace,
            opts,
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
    let mut handled_overrides: HashSet<AssetId> = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
        handled_overrides: &mut HashSet<AssetId>,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        dry_run: bool,
        cursor: &mut SampleCursor,
        report: &mut ReplaceReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let mut count = 0usize;
                let mut title_before = None;
                if opts.include_titles {
                    let mut candidate = node.title.clone();
                    let tc = replace_in_string(&mut candidate, find, replace, opts);
                    if tc > 0 {
                        if cursor.wants(node.id) {
                            let segs = replace_segments(&node.title, find, replace, opts);
                            report.samples.push(sample_from_segments(
                                node.id,
                                None,
                                tc,
                                Vec::new(),
                                segs,
                            ));
                        }
                        cursor.count(node.id);
                        if !dry_run {
                            title_before = Some(std::mem::replace(&mut node.title, candidate));
                        }
                        count += tc;
                    }
                }
                for bidx in 0..node.blocks.len() {
                    if masked_paired_image_at(&node.blocks, bidx, image_overrides).is_some() {
                        continue;
                    }
                    let wants = cursor.wants(node.id);
                    let has_image = wants && node.blocks[bidx].contains_image();
                    let before_snap = wants.then(|| {
                        let handled_before = if has_image {
                            snapshot_block_handled(&node.blocks[bidx], handled_overrides)
                        } else {
                            HashSet::new()
                        };
                        let block_before = (!dry_run).then(|| node.blocks[bidx].clone());
                        let overrides_before = if !dry_run && has_image {
                            snapshot_block_overrides(&node.blocks[bidx], image_overrides)
                        } else {
                            BTreeMap::new()
                        };
                        (block_before, overrides_before, handled_before)
                    });
                    let bc = if dry_run {
                        replace_in_block(
                            &mut node.blocks[bidx].clone(),
                            image_overrides,
                            handled_overrides,
                            find,
                            replace,
                            opts,
                            true,
                        )
                    } else {
                        replace_in_block(
                            &mut node.blocks[bidx],
                            image_overrides,
                            handled_overrides,
                            find,
                            replace,
                            opts,
                            false,
                        )
                    };
                    if bc == 0 {
                        continue;
                    }
                    if let Some((block_before, overrides_before, handled_before)) = before_snap {
                        let segs = if let Some(ref blk) = block_before {
                            replace_block_segments(
                                blk,
                                &overrides_before,
                                &handled_before,
                                find,
                                replace,
                                opts,
                            )
                        } else {
                            replace_block_segments(
                                &node.blocks[bidx],
                                image_overrides,
                                &handled_before,
                                find,
                                replace,
                                opts,
                            )
                        };
                        report.samples.push(sample_from_segments(
                            node.id,
                            Some(bidx),
                            bc,
                            Vec::new(),
                            segs,
                        ));
                    }
                    cursor.count(node.id);
                    count += bc;
                }
                if count > 0 {
                    report.replacements += count;
                    report.affected_nodes.push(node.id);
                    report.by_node.push(NodeMatchCount {
                        node_id: node.id,
                        title: title_before.unwrap_or_else(|| node.title.clone()),
                        count,
                    });
                }
            }
            walk(
                &mut node.children,
                scope,
                image_overrides,
                handled_overrides,
                find,
                replace,
                opts,
                dry_run,
                cursor,
                report,
            );
        }
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        image_overrides,
        &mut handled_overrides,
        find,
        replace,
        opts,
        dry_run,
        &mut cursor,
        &mut report,
    );
    report.samples_total = cursor.seen;

    Ok(report)
}

fn validate_caption_replacements(
    nodes: &[LiteraryNode],
    scope: Option<&HashSet<NodeId>>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    checked: &mut HashSet<AssetId>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> Result<(), String> {
    fn check_blocks(
        blocks: &[Block],
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        checked: &mut HashSet<AssetId>,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
    ) -> Result<(), String> {
        for block in blocks {
            match block {
                Block::Image {
                    asset_id, caption, ..
                } => match active_image_caption(
                    asset_id,
                    caption.as_deref(),
                    image_overrides,
                    checked,
                ) {
                    ActiveImageCaption::Override(ov) => {
                        checked.insert(asset_id.clone());
                        let mut cand = ov.to_string();
                        if replace_in_string(&mut cand, find, replace, opts) > 0 {
                            let field = format!("caption_override on image '{}'", asset_id.0);
                            validate_text_field(&cand, &field, MAX_IMAGE_CAPTION_CHARS)?;
                        }
                    }
                    ActiveImageCaption::Source(src) => {
                        let mut cand = src.to_string();
                        if replace_in_string(&mut cand, find, replace, opts) > 0 {
                            let src_chars = src.chars().count();
                            let cand_chars = cand.chars().count();
                            // Preserve already-over-limit imported captions on non-lengthening
                            // replacements (and Find dry-runs), while rejecting any edit that
                            // pushes a caption past 500 chars or lengthens an over-limit one.
                            if cand.contains('\0')
                                || (cand_chars > MAX_IMAGE_CAPTION_CHARS && cand_chars > src_chars)
                            {
                                let field = format!("image caption on image '{}'", asset_id.0);
                                validate_text_field(&cand, &field, MAX_IMAGE_CAPTION_CHARS)?;
                            }
                        }
                    }
                    ActiveImageCaption::Hidden | ActiveImageCaption::None => {}
                },
                Block::BlockQuote(children) => {
                    check_blocks(children, image_overrides, checked, find, replace, opts)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    for node in nodes {
        if scope.map(|s| s.contains(&node.id)).unwrap_or(true) {
            check_blocks(&node.blocks, image_overrides, checked, find, replace, opts)?;
        }
        validate_caption_replacements(
            &node.children,
            scope,
            image_overrides,
            checked,
            find,
            replace,
            opts,
        )?;
    }
    Ok(())
}

fn replace_block_segments(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &HashSet<AssetId>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> Vec<DiffSegment> {
    match block {
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let mut out = vec![DiffSegment {
                text: format!("[Image: {}]", asset_id.0),
                after: None,
                rule: None,
            }];
            match active_image_caption(
                asset_id,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            ) {
                ActiveImageCaption::Hidden => {}
                ActiveImageCaption::Override(ov) => {
                    out.push(DiffSegment {
                        text: ": ".into(),
                        after: None,
                        rule: None,
                    });
                    out.extend(replace_segments(ov, find, replace, opts));
                }
                ActiveImageCaption::Source(c) => {
                    out.push(DiffSegment {
                        text: ": ".into(),
                        after: None,
                        rule: None,
                    });
                    out.extend(replace_segments(c, find, replace, opts));
                }
                ActiveImageCaption::None => {
                    if matches!(
                        image_caption_state(image_overrides, asset_id),
                        ImageCaptionState::Source
                    ) && !alt.is_empty()
                    {
                        out.push(DiffSegment {
                            text: format!(" (alt: {alt})"),
                            after: None,
                            rule: None,
                        });
                    }
                }
            }
            out
        }
        Block::BlockQuote(children) => {
            let mut out = Vec::new();
            let mut preview_handled = handled_overrides.clone();
            let mut emitted_any = false;
            for (idx, child) in children.iter().enumerate() {
                if masked_paired_image_at(children, idx, image_overrides).is_some() {
                    continue;
                }
                if emitted_any {
                    out.push(DiffSegment {
                        text: "\n".into(),
                        after: None,
                        rule: None,
                    });
                }
                out.extend(replace_block_segments(
                    child,
                    image_overrides,
                    &preview_handled,
                    find,
                    replace,
                    opts,
                ));
                mark_image_overrides_seen(child, image_overrides, &mut preview_handled);
                emitted_any = true;
            }
            out
        }
        _ => replace_segments(&block.plain_text(), find, replace, opts),
    }
}

fn snapshot_block_handled(block: &Block, handled: &HashSet<AssetId>) -> HashSet<AssetId> {
    fn collect(block: &Block, src: &HashSet<AssetId>, out: &mut HashSet<AssetId>) {
        match block {
            Block::Image { asset_id, .. } => {
                if src.contains(asset_id) {
                    out.insert(asset_id.clone());
                }
            }
            Block::BlockQuote(children) => {
                for child in children {
                    collect(child, src, out);
                }
            }
            _ => {}
        }
    }
    let mut out = HashSet::new();
    collect(block, handled, &mut out);
    out
}

fn snapshot_block_overrides(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> BTreeMap<AssetId, ImageSpec> {
    fn collect(
        block: &Block,
        src: &BTreeMap<AssetId, ImageSpec>,
        out: &mut BTreeMap<AssetId, ImageSpec>,
    ) {
        match block {
            Block::Image { asset_id, .. } => {
                if let Some(spec) = src.get(asset_id) {
                    out.insert(asset_id.clone(), spec.clone());
                }
            }
            Block::BlockQuote(children) => {
                for child in children {
                    collect(child, src, out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    collect(block, image_overrides, &mut out);
    out
}

fn mark_image_overrides_seen(
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    seen: &mut HashSet<AssetId>,
) {
    match block {
        Block::Image { asset_id, .. } => {
            if matches!(
                image_caption_state(image_overrides, asset_id),
                ImageCaptionState::Override(_)
            ) {
                seen.insert(asset_id.clone());
            }
        }
        Block::BlockQuote(children) => {
            for child in children {
                mark_image_overrides_seen(child, image_overrides, seen);
            }
        }
        _ => {}
    }
}

pub(super) fn replace_in_block(
    block: &mut Block,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> usize {
    match block {
        Block::Paragraph {
            content: inlines, ..
        }
        | Block::Heading {
            content: inlines, ..
        } => replace_in_inlines(inlines, find, replace, opts),
        Block::BlockQuote(blocks) => {
            let mut total = 0;
            for idx in 0..blocks.len() {
                if masked_paired_image_at(blocks, idx, image_overrides).is_some() {
                    continue;
                }
                total += replace_in_block(
                    &mut blocks[idx],
                    image_overrides,
                    handled_overrides,
                    find,
                    replace,
                    opts,
                    dry_run,
                );
            }
            total
        }
        Block::List { items, .. } => items
            .iter_mut()
            .map(|item| replace_in_inlines(item, find, replace, opts))
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total += replace_in_inlines(cell, find, replace, opts);
            }
            for row in rows {
                for cell in row {
                    total += replace_in_inlines(cell, find, replace, opts);
                }
            }
            total
        }
        Block::Image {
            asset_id, caption, ..
        } => match resolve_editable_image_caption(
            asset_id,
            caption,
            image_overrides,
            handled_overrides,
        ) {
            EditableImageCaption::Skip => 0,
            EditableImageCaption::Override(ov_mut) => {
                if dry_run {
                    replace_in_string(&mut ov_mut.clone(), find, replace, opts)
                } else {
                    replace_in_string(ov_mut, find, replace, opts)
                }
            }
            EditableImageCaption::Source(c_mut) => replace_in_string(c_mut, find, replace, opts),
        },
        _ => 0,
    }
}

/// Replaces matches across an inline sequence (including phrases crossing `Emphasis`/`Strong`
/// boundaries or `LineBreak`s) so `replace_text` matches the exact visible text shown by `read_chapter`.
fn replace_in_inlines(
    inlines: &mut Vec<Inline>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> usize {
    if find.is_empty() || inlines.is_empty() {
        return 0;
    }

    // Also run inside footnotes independently (footnotes render in brackets in plain_text,
    // and their body text shouldn't merge across the enclosing sentence boundary).
    let mut footnote_hits = 0usize;
    fn replace_footnotes(
        inlines: &mut [Inline],
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        hits: &mut usize,
    ) {
        for i in inlines {
            match i {
                Inline::Footnote(children) => {
                    *hits += replace_in_inlines(children, find, replace, opts);
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    replace_footnotes(children, find, replace, opts, hits);
                }
                _ => {}
            }
        }
    }
    replace_footnotes(inlines, find, replace, opts, &mut footnote_hits);

    // Flatten non-footnote leaves in reading order while tracking each byte's leaf owner.
    #[derive(Clone, Copy)]
    struct CharOwner {
        leaf_id: usize,
        byte_start: usize,
        byte_end: usize,
        is_linebreak: bool,
    }

    let mut flat = String::new();
    let mut owners: Vec<CharOwner> = Vec::new();
    let mut leaf_count = 0usize;

    fn collect_leaves(
        inlines: &[Inline],
        flat: &mut String,
        owners: &mut Vec<CharOwner>,
        leaf_count: &mut usize,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(s)
                | Inline::Superscript(s)
                | Inline::Subscript(s)
                | Inline::Ruby { base: s, .. } => {
                    let id = *leaf_count;
                    *leaf_count += 1;
                    for (b_idx, ch) in s.char_indices() {
                        flat.push(ch);
                        owners.push(CharOwner {
                            leaf_id: id,
                            byte_start: b_idx,
                            byte_end: b_idx + ch.len_utf8(),
                            is_linebreak: false,
                        });
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    collect_leaves(children, flat, owners, leaf_count);
                }
                Inline::LineBreak => {
                    let id = *leaf_count;
                    *leaf_count += 1;
                    flat.push(' ');
                    owners.push(CharOwner {
                        leaf_id: id,
                        byte_start: 0,
                        byte_end: 0,
                        is_linebreak: true,
                    });
                }
                Inline::Footnote(_) => {
                    // Sentinel prevents a match from bridging prose across an embedded footnote.
                    flat.push('\u{FFFC}');
                    owners.push(CharOwner {
                        leaf_id: usize::MAX,
                        byte_start: 0,
                        byte_end: 0,
                        is_linebreak: false,
                    });
                }
            }
        }
    }

    collect_leaves(inlines, &mut flat, &mut owners, &mut leaf_count);
    let ranges: Vec<(usize, usize)> =
        find_match_char_ranges(&flat, find, opts.case_sensitive, opts.whole_word)
            .into_iter()
            .filter(|&(s, e)| {
                s < e && e <= owners.len() && owners[s..e].iter().all(|o| o.leaf_id != usize::MAX)
            })
            .collect();
    if ranges.is_empty() {
        return footnote_hits;
    }

    // Build per-leaf edit operations: for text leaves, sorted non-overlapping (byte_start, byte_end, repl);
    // for LineBreak leaves, either keep, delete (`Some("")`), or replace with `Inline::Text(repl)`.
    let mut text_edits: Vec<Vec<(usize, usize, String)>> = vec![Vec::new(); leaf_count];
    let mut lb_edits: Vec<Option<String>> = vec![None; leaf_count];

    for &(c_start, c_end) in &ranges {
        if c_start >= c_end || c_end > owners.len() {
            continue;
        }
        let mut placed_replacement = false;
        let mut idx = c_start;
        while idx < c_end {
            let owner = owners[idx];
            if owner.is_linebreak {
                let repl = if !placed_replacement {
                    placed_replacement = true;
                    replace.to_string()
                } else {
                    String::new()
                };
                lb_edits[owner.leaf_id] = Some(repl);
                idx += 1;
            } else {
                let lid = owner.leaf_id;
                let b_start = owner.byte_start;
                let mut b_end = owner.byte_end;
                idx += 1;
                while idx < c_end && !owners[idx].is_linebreak && owners[idx].leaf_id == lid {
                    b_end = owners[idx].byte_end;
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

    let mut cursor = 0usize;
    apply_edits(inlines, &text_edits, &lb_edits, &mut cursor);
    footnote_hits + ranges.len()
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
    // Case-insensitive matching runs on the lowercase fold, which may be longer than the
    // source; each folded char remembers its source char and whether it starts or ends it.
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

pub(super) fn replace_in_string(
    s: &mut String,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> usize {
    let ranges = find_match_char_ranges(s, find, opts.case_sensitive, opts.whole_word);
    if ranges.is_empty() {
        return 0;
    }
    let byte_at: Vec<usize> = s
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(s.len()))
        .collect();
    let mut out = String::with_capacity(s.len());
    let mut copy_from = 0usize;
    for &(start, end) in &ranges {
        out.push_str(&s[copy_from..byte_at[start]]);
        out.push_str(replace);
        copy_from = byte_at[end];
    }
    out.push_str(&s[copy_from..]);
    *s = out;
    ranges.len()
}
