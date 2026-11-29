use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{
    AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, primary_lang_subtag,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditBlockResult {
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadableBlock {
    pub index: usize,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<AssetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterView {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub word_count: usize,
    pub total_blocks: usize,
    pub blocks: Vec<ReadableBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeMatchCount {
    pub node_id: NodeId,
    /// The title as it reads before this run.
    pub title: String,
    pub count: usize,
}

/// One rule of the smart-typography pass. Each substitution belongs to exactly one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartRule {
    /// Exact `...` → `…` (4+ dot leaders stay).
    Ellipsis,
    /// `--` / `---` → `—`.
    Dashes,
    /// `"` and doubled `''` → the language's double quotes.
    DoubleQuotes,
    /// `'` → `‘` `’`, leading elisions (`’tis`), stray curly quotes in contractions.
    SingleQuotes,
    /// `"` / `'` after a digit → `″` / `′`.
    Primes,
    /// Hebrew gershayim (`״`) and geresh (`׳`).
    Hebrew,
    /// Runs of spaces collapse to one.
    Spaces,
}

impl SmartRule {
    pub const ALL: [SmartRule; 7] = [
        SmartRule::Ellipsis,
        SmartRule::Dashes,
        SmartRule::DoubleQuotes,
        SmartRule::SingleQuotes,
        SmartRule::Primes,
        SmartRule::Hebrew,
        SmartRule::Spaces,
    ];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// Which changed items a report carries as samples: optionally one node's only, skipping
/// `offset` and keeping at most `limit` (capped at [`MAX_SAMPLE_LIMIT`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampleWindow {
    #[serde(default)]
    pub node_id: Option<NodeId>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_sample_limit")]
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmartTypographyOptions {
    /// Rules to run; `None` runs every rule.
    #[serde(default)]
    pub rules: Option<Vec<SmartRule>>,
    #[serde(default)]
    pub samples: SampleWindow,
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
pub struct DiffSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<SmartRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypographyDiffSample {
    pub node_id: NodeId,
    /// `None` means the node's title; `Some(idx)` means block index `idx`.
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypographyCleanReport {
    pub dry_run: bool,
    pub blocks_modified: usize,
    pub titles_modified: usize,
    /// Every substitution the run makes (or would make), titles included.
    #[serde(default)]
    pub substitutions: usize,
    /// Substitutions per rule that ran.
    #[serde(default)]
    pub by_rule: BTreeMap<SmartRule, usize>,
    /// Changed nodes in reading order.
    #[serde(default)]
    pub by_node: Vec<NodeTypographyCount>,
    /// Changed items (titles and blocks) the sample window selects from.
    #[serde(default)]
    pub samples_total: usize,
    pub samples: Vec<TypographyDiffSample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeTypographyCount {
    pub node_id: NodeId,
    /// The title as it reads before this run.
    pub title: String,
    /// Blocks changed (the title is not counted here).
    pub blocks: usize,
    pub substitutions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoilerplateCandidate {
    pub node_id: NodeId,
    pub title: String,
    pub kind: NodeKind,
    pub word_count: usize,
    pub reason: String,
}

/// Returns a numbered, human/agent-readable slice of blocks in a node.
pub fn read_chapter(
    work: &Work,
    node_id: NodeId,
    offset: usize,
    limit: usize,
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
            let (asset_id, caption, alt) = match b {
                Block::Image {
                    asset_id,
                    alt,
                    caption,
                } => (
                    Some(asset_id.clone()),
                    caption.clone(),
                    (!alt.is_empty()).then(|| alt.clone()),
                ),
                _ => (None, None, None),
            };
            ReadableBlock {
                index: offset + i,
                kind: match b {
                    Block::Paragraph(_) => "paragraph",
                    Block::Heading { .. } => "heading",
                    Block::SceneBreak => "scene_break",
                    Block::BlockQuote(_) => "blockquote",
                    Block::List { ordered: true, .. } => "ordered_list",
                    Block::List { ordered: false, .. } => "unordered_list",
                    Block::Table { .. } => "table",
                    Block::Image { .. } => "image",
                }
                .to_string(),
                text: b.plain_text(),
                asset_id,
                caption,
                alt,
            }
        })
        .collect();

    Some(ChapterView {
        node_id: node.id,
        kind: node.kind,
        title: node.title.clone(),
        word_count: node.word_count(),
        total_blocks: node.blocks.len(),
        blocks,
    })
}

/// Updates the text of a single block (paragraph, heading, or image caption) cleanly.
/// Returns `changed: false` on a no-op edit without destroying inline ruby/styling, and
/// splices only the changed character span so untouched `Inline::Ruby`, `Emphasis`, `Strong`,
/// `Superscript`, `Subscript`, and `Footnote` nodes survive targeted typo fixes.
pub fn edit_block_text(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: String,
) -> Result<EditBlockResult, String> {
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if node.blocks.is_empty() && !node.children.is_empty() {
        return Err(format!(
            "node {} is a container with no direct text blocks; target a child chapter node instead",
            node_id.0
        ));
    }
    let block = node
        .blocks
        .get_mut(block_index)
        .ok_or_else(|| format!("block index {block_index} out of bounds"))?;

    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => {
            let old_plain = plain_text_of_inlines(inlines);
            if new_text == old_plain {
                return Ok(EditBlockResult {
                    changed: false,
                    warnings: Vec::new(),
                });
            }
            let warnings = splice_inlines_preserving_structure(inlines, &old_plain, &new_text);
            Ok(EditBlockResult {
                changed: true,
                warnings,
            })
        }
        Block::Image { caption, .. } => {
            let next = if new_text.trim().is_empty() {
                None
            } else {
                Some(new_text)
            };
            if *caption == next {
                return Ok(EditBlockResult {
                    changed: false,
                    warnings: Vec::new(),
                });
            }
            *caption = next;
            Ok(EditBlockResult {
                changed: true,
                warnings: Vec::new(),
            })
        }
        _ => Err(
            "cannot set plain text on a scene_break, list, table, or nested blockquote directly"
                .into(),
        ),
    }
}

fn plain_text_of_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        i.plain_text(&mut s);
    }
    s
}

fn inline_plain_char_len(inline: &Inline) -> usize {
    let mut s = String::new();
    inline.plain_text(&mut s);
    s.chars().count()
}

/// Applies the minimal single-span character diff between `old_plain` and `new_text` directly
/// inside `inlines`, keeping every untouched `Inline::Ruby`, `Emphasis`, `Strong`, `Footnote`,
/// `Superscript`, `Subscript`, and `LineBreak` node completely intact.
fn splice_inlines_preserving_structure(
    inlines: &mut Vec<Inline>,
    old_plain: &str,
    new_text: &str,
) -> Vec<String> {
    let old_chars: Vec<char> = old_plain.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();

    let mut prefix = 0usize;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix + prefix < old_chars.len()
        && suffix + prefix < new_chars.len()
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_start = prefix;
    let old_end = old_chars.len() - suffix;
    let replacement: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();

    struct SpliceCtx<'a> {
        old_start: usize,
        old_end: usize,
        replacement: &'a str,
        inserted: bool,
        lost_ruby: usize,
        lost_footnotes: usize,
    }

    fn splice_str(s: &str, node_start: usize, ctx: &mut SpliceCtx<'_>) -> String {
        let chars: Vec<char> = s.chars().collect();
        let node_end = node_start + chars.len();
        let cut_start = ctx.old_start.clamp(node_start, node_end) - node_start;
        let cut_end = ctx.old_end.clamp(node_start, node_end) - node_start;
        let mut out = String::with_capacity(s.len() + ctx.replacement.len());
        out.extend(&chars[..cut_start]);
        if !ctx.inserted {
            out.push_str(ctx.replacement);
            ctx.inserted = true;
        }
        out.extend(&chars[cut_end..]);
        out
    }

    fn walk(nodes: Vec<Inline>, pos: &mut usize, ctx: &mut SpliceCtx<'_>) -> Vec<Inline> {
        let mut out = Vec::with_capacity(nodes.len() + 1);
        for node in nodes {
            // Handle pure insertion landing cleanly at a node boundary before a non-Text node
            // (so inserting adjacent to an Inline::Ruby or Inline::Footnote leaves it untouched).
            if ctx.old_start == ctx.old_end
                && !ctx.inserted
                && *pos == ctx.old_start
                && !matches!(node, Inline::Text(_))
            {
                if !ctx.replacement.is_empty() {
                    out.push(Inline::Text(ctx.replacement.to_string()));
                }
                ctx.inserted = true;
            }

            let len = inline_plain_char_len(&node);
            let node_start = *pos;
            let node_end = node_start + len;

            // Entirely before or entirely after the edited range (and not a pure insertion inside it).
            let untouched = if ctx.old_start == ctx.old_end {
                ctx.inserted || ctx.old_start < node_start || ctx.old_start > node_end
            } else {
                node_end <= ctx.old_start || node_start >= ctx.old_end
            };

            if untouched {
                out.push(node);
                *pos = node_end;
                continue;
            }

            // Pure insertion at the exact end of a non-Text node: keep the node untouched and
            // let the next boundary (or trailing flush) emit the inserted text.
            if ctx.old_start == ctx.old_end
                && ctx.old_start == node_end
                && !matches!(node, Inline::Text(_))
            {
                out.push(node);
                *pos = node_end;
                continue;
            }

            match node {
                Inline::Text(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Superscript(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Superscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Subscript(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Subscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Emphasis(children) => {
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Emphasis(next));
                    }
                }
                Inline::Strong(children) => {
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Strong(next));
                    }
                }
                Inline::Ruby { base, .. } => {
                    ctx.lost_ruby += 1;
                    let next = splice_str(&base, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Footnote(children) => {
                    ctx.lost_footnotes += 1;
                    let mut fn_plain = String::new();
                    Inline::Footnote(children).plain_text(&mut fn_plain);
                    let next = splice_str(&fn_plain, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::LineBreak => {
                    if !ctx.inserted {
                        if !ctx.replacement.is_empty() {
                            out.push(Inline::Text(ctx.replacement.to_string()));
                        }
                        ctx.inserted = true;
                    }
                    *pos = node_end;
                }
            }
        }
        out
    }

    let mut ctx = SpliceCtx {
        old_start,
        old_end,
        replacement: &replacement,
        inserted: false,
        lost_ruby: 0,
        lost_footnotes: 0,
    };
    let mut pos = 0usize;
    let orig = std::mem::take(inlines);
    let mut next = walk(orig, &mut pos, &mut ctx);
    let (inserted, lost_ruby, lost_footnotes) = (ctx.inserted, ctx.lost_ruby, ctx.lost_footnotes);
    if !inserted && !replacement.is_empty() {
        next.push(Inline::Text(replacement));
    }

    let mut warnings = Vec::new();
    if plain_text_of_inlines(&next) != new_text {
        *inlines = vec![Inline::Text(new_text.to_string())];
        warnings.push(
            "block structure could not be partially spliced; replaced block with plain text".into(),
        );
    } else {
        *inlines = next;
        if lost_ruby > 0 {
            warnings.push(format!(
                "edited span overlapped {} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved",
                lost_ruby
            ));
        }
        if lost_footnotes > 0 {
            warnings.push(format!(
                "edited span overlapped {} inline footnote(s) which were flattened to plain text",
                lost_footnotes
            ));
        }
    }
    warnings
}

/// Deletes a specific block (e.g. an inline scraper ad or Gutenberg header line).
pub fn delete_block(work: &mut Work, node_id: NodeId, block_index: usize) -> Result<(), String> {
    delete_blocks(work, node_id, &[block_index])?;
    Ok(())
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
    let mut unique: Vec<usize> = Vec::with_capacity(block_indices.len());
    for &idx in block_indices {
        if idx >= len {
            return Err(format!(
                "block index {idx} out of bounds (total blocks: {len})"
            ));
        }
        if unique.contains(&idx) {
            return Err(format!("duplicate block index {idx} in block_indices"));
        }
        unique.push(idx);
    }
    unique.sort_unstable_by(|a, b| b.cmp(a));
    for idx in &unique {
        node.blocks.remove(*idx);
    }
    Ok(unique.len())
}

/// Picks which changed items become samples, counting every changed item it is offered.
struct SampleCursor {
    window: SampleWindow,
    /// Changed items seen so far that pass the node filter.
    seen: usize,
}

impl SampleCursor {
    fn new(window: SampleWindow) -> Self {
        Self {
            window: SampleWindow {
                limit: window.limit.min(MAX_SAMPLE_LIMIT),
                ..window
            },
            seen: 0,
        }
    }

    /// Whether the next changed item of `node_id` falls inside the window.
    fn wants(&self, node_id: NodeId) -> bool {
        self.window.node_id.is_none_or(|n| n == node_id)
            && self.seen >= self.window.offset
            && self.seen < self.window.offset.saturating_add(self.window.limit)
    }

    /// Counts one changed item of `node_id`.
    fn count(&mut self, node_id: NodeId) {
        if self.window.node_id.is_none_or(|n| n == node_id) {
            self.seen += 1;
        }
    }
}

fn sample_from_segments(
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

/// Deterministic find-and-replace across either specified nodes (containers automatically expanded)
/// or the entire work, with full `dry_run` preview support, per-node counts and paged samples.
pub fn replace_text(
    work: &mut Work,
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

    let mut report = ReplaceReport {
        dry_run,
        replacements: 0,
        affected_nodes: Vec::new(),
        by_node: Vec::new(),
        samples_total: 0,
        samples: Vec::new(),
    };
    let mut cursor = SampleCursor::new(opts.samples);

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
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
                for (bidx, block) in node.blocks.iter_mut().enumerate() {
                    let wants = cursor.wants(node.id);
                    let before_text = wants.then(|| block.plain_text());
                    let bc = if dry_run {
                        replace_in_block(&mut block.clone(), find, replace, opts)
                    } else {
                        replace_in_block(block, find, replace, opts)
                    };
                    if bc == 0 {
                        continue;
                    }
                    if let Some(text) = before_text {
                        let segs = replace_segments(&text, find, replace, opts);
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

/// Applies (or previews when `dry_run = true`) craft bookbinding smart typography cleanup.
/// Expands container IDs in `scope`, runs only `opts.rules` when given, and guarantees strict
/// idempotency for every subset of rules.
pub fn apply_smart_typography(
    work: &mut Work,
    scope: Option<&[NodeId]>,
    dry_run: bool,
    opts: &SmartTypographyOptions,
) -> Result<TypographyCleanReport, String> {
    let expanded_scope: Option<HashSet<NodeId>> = match scope {
        Some(ids) => Some(work.expand_node_ids(ids)?.into_iter().collect()),
        None => None,
    };

    let mut report = TypographyCleanReport {
        dry_run,
        blocks_modified: 0,
        titles_modified: 0,
        substitutions: 0,
        by_rule: BTreeMap::new(),
        by_node: Vec::new(),
        samples_total: 0,
        samples: Vec::new(),
    };

    let lang = work.effective_language().map(str::to_string);
    let mut pass = SmartPass::new(lang.as_deref(), RuleMask::from_rules(opts.rules.as_deref()));
    pass.write = !dry_run;
    let mut cursor = SampleCursor::new(opts.samples);

    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        pass: &mut SmartPass,
        cursor: &mut SampleCursor,
        report: &mut TypographyCleanReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let mut node_subs = 0usize;
                let mut node_blocks = 0usize;

                let title_before = pass.write.then(|| node.title.clone());
                pass.begin(cursor.wants(node.id));
                let n = pass.leaf(&mut node.title);
                if n > 0 {
                    let (rules, segs) = pass.finish();
                    if let Some(segs) = segs {
                        report
                            .samples
                            .push(sample_from_segments(node.id, None, n, rules, segs));
                    }
                    cursor.count(node.id);
                    report.titles_modified += 1;
                    node_subs += n;
                }

                for (bidx, block) in node.blocks.iter_mut().enumerate() {
                    pass.begin(cursor.wants(node.id));
                    let n = smarten_block(block, pass);
                    if n == 0 {
                        continue;
                    }
                    let (rules, segs) = pass.finish();
                    if let Some(segs) = segs {
                        report.samples.push(sample_from_segments(
                            node.id,
                            Some(bidx),
                            n,
                            rules,
                            segs,
                        ));
                    }
                    cursor.count(node.id);
                    node_blocks += 1;
                    node_subs += n;
                }

                if node_subs > 0 {
                    report.blocks_modified += node_blocks;
                    report.substitutions += node_subs;
                    report.by_node.push(NodeTypographyCount {
                        node_id: node.id,
                        title: title_before.unwrap_or_else(|| node.title.clone()),
                        blocks: node_blocks,
                        substitutions: node_subs,
                    });
                }
            }
            walk(&mut node.children, scope, pass, cursor, report);
        }
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        &mut pass,
        &mut cursor,
        &mut report,
    );
    report.samples_total = cursor.seen;
    for rule in SmartRule::ALL {
        let n = pass.by_rule[rule as usize];
        if n > 0 {
            report.by_rule.insert(rule, n);
        }
    }
    Ok(report)
}

fn is_cover_title(title_low: &str) -> bool {
    let trimmed = title_low.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
    trimmed == "cover"
        || trimmed == "cover page"
        || trimmed == "title page"
        || trimmed.ends_with("-cover")
        || trimmed.ends_with("_cover")
}

/// Returns `true` ONLY for unmistakable non-story wrapper / colophon / license nodes
/// that should be omitted from default volumes (preserving real Preface, Author's Note,
/// Glossary, Index, Epilogue, Afterword, and illustrated Frontispiece plates).
pub fn is_auto_excluded_boilerplate(node: &LiteraryNode) -> bool {
    let title_low = node.title.trim().to_ascii_lowercase();
    let has_images = node.blocks.iter().any(|b| matches!(b, Block::Image { .. }));
    let sample: String = node
        .blocks
        .iter()
        .take(5)
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();

    // Pure cover wrapper or tiny non-illustrated navigation/copyright shell
    if node.kind == NodeKind::FrontMatter
        && node.word_count() < 15
        && (!has_images || is_cover_title(&title_low))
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

/// Inspects nodes and surfaces suspected boilerplate (Project Gutenberg legal text,
/// webnovel scraper colophons, generated HTML TOCs) without falsely flagging real story
/// chapters, Glossaries, Indexes, or illustrated plate pages.
pub fn detect_boilerplate(work: &Work) -> Vec<BoilerplateCandidate> {
    let mut out = Vec::new();
    for node in work.reading_order_nodes() {
        let title_low = node.title.trim().to_ascii_lowercase();
        let has_images = node.blocks.iter().any(|b| matches!(b, Block::Image { .. }));
        let sample: String = node
            .blocks
            .iter()
            .take(5)
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();

        let reason = if !has_images
            && (title_low.contains("gutenberg")
                || sample.contains("full project gutenberg")
                || sample.contains("project gutenberg license")
                || sample.contains("this ebook is for the use of anyone"))
        {
            Some("Project Gutenberg boilerplate / license")
        } else if node.kind == NodeKind::BackMatter
            && node.word_count() <= 3
            && (title_low.starts_with("image wrapper:") || title_low.contains("gutenberg"))
        {
            Some("Auxiliary lightbox image wrapper page (excluded from default volume)")
        } else if (title_low == "information" || title_low == "notes" || node.word_count() < 200)
            && (sample.contains("9kafe.com")
                || sample.contains("ebook from ")
                || sample.contains("previous index next"))
        {
            Some("E-book scraper colophon / notes")
        } else if matches!(
            title_low.as_str(),
            "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
        ) {
            Some(
                "Source HTML Table of Contents (Quire can generate a print TOC with exact page numbers)",
            )
        } else if node.kind == NodeKind::FrontMatter
            && node.word_count() < 15
            && !matches!(title_low.as_str(), "half title" | "title page")
            && (!has_images || is_cover_title(&title_low))
        {
            Some("Sparse front-matter wrapper (e.g. cover image wrapper)")
        } else if title_low.contains("transcriber")
            || (title_low == "notes"
                && node.word_count() < 120
                && (sample.contains("transcrib")
                    || sample.contains("gutenberg")
                    || sample.contains("ebook")
                    || sample.contains("http")))
        {
            Some("Transcriber or scraper notes")
        } else {
            None
        };

        if let Some(r) = reason {
            out.push(BoilerplateCandidate {
                node_id: node.id,
                title: node.title.clone(),
                kind: node.kind,
                word_count: node.word_count(),
                reason: r.to_string(),
            });
        }
    }
    out
}

fn replace_in_block(block: &mut Block, find: &str, replace: &str, opts: &ReplaceOptions) -> usize {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => replace_in_inlines(inlines, find, replace, opts),
        Block::BlockQuote(blocks) => blocks
            .iter_mut()
            .map(|b| replace_in_block(b, find, replace, opts))
            .sum(),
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
            caption: Some(c), ..
        } => replace_in_string(c, find, replace, opts),
        _ => 0,
    }
}

/// Replaces matches across an inline sequence—including phrases that cross `Emphasis`/`Strong`
/// boundaries or `LineBreak`s—so `replace_text` matches the exact visible text shown by `read_chapter`.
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
                Inline::Footnote(_) => {}
            }
        }
    }

    collect_leaves(inlines, &mut flat, &mut owners, &mut leaf_count);
    let ranges = find_match_char_ranges(&flat, find, opts.case_sensitive, opts.whole_word);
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
fn find_match_char_ranges(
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

fn replace_in_string(s: &mut String, find: &str, replace: &str, opts: &ReplaceOptions) -> usize {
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

/// The set of rules a pass runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RuleMask(u8);

impl RuleMask {
    const ALL: RuleMask = RuleMask(0x7f);

    fn from_rules(rules: Option<&[SmartRule]>) -> Self {
        match rules {
            None => Self::ALL,
            Some(list) => RuleMask(list.iter().fold(0, |m, r| m | r.bit())),
        }
    }

    fn has(self, rule: SmartRule) -> bool {
        self.0 & rule.bit() != 0
    }
}

/// One smart-typography walk over text leaves: counts substitutions per rule, writes the result
/// back when `write` is set, and records the current block's changes when tracing.
struct SmartPass {
    open_dq: char,
    close_dq: char,
    rules: RuleMask,
    write: bool,
    by_rule: [usize; SmartRule::ALL.len()],
    /// Rules that changed the current block.
    block_rules: u8,
    /// The current block's text as unchanged runs and changes, when it may become a sample.
    trace: Option<Vec<DiffSegment>>,
}

impl SmartPass {
    fn new(lang: Option<&str>, rules: RuleMask) -> Self {
        let (open_dq, close_dq) = quote_pair_for_lang(lang);
        Self {
            open_dq,
            close_dq,
            rules,
            write: true,
            by_rule: [0; SmartRule::ALL.len()],
            block_rules: 0,
            trace: None,
        }
    }

    /// Starts a new block (or title), tracing its text when it may become a sample.
    fn begin(&mut self, trace: bool) {
        self.block_rules = 0;
        self.trace = trace.then(Vec::new);
    }

    /// The rules and traced segments of the block started by the last `begin`.
    fn finish(&mut self) -> (Vec<SmartRule>, Option<Vec<DiffSegment>>) {
        let rules = SmartRule::ALL
            .into_iter()
            .filter(|r| self.block_rules & r.bit() != 0)
            .collect();
        (rules, self.trace.take())
    }

    /// Text shown in a sample but never changed (separators, ruby bases, alt text).
    fn literal(&mut self, text: &str) {
        if let Some(trace) = self.trace.as_mut() {
            push_same(trace, text);
        }
    }

    /// Smartens one text leaf in place (when writing) and returns its substitution count.
    fn leaf(&mut self, s: &mut String) -> usize {
        let mut out = String::with_capacity(s.len() + 8);
        let n = self.smarten(s, &mut out);
        if n > 0 && self.write {
            *s = out;
        }
        n
    }

    fn record(&mut self, src: &str, emitted: &str, rule: SmartRule) {
        self.by_rule[rule as usize] += 1;
        self.block_rules |= rule.bit();
        if let Some(trace) = self.trace.as_mut() {
            trace.push(DiffSegment {
                text: src.to_string(),
                after: Some(emitted.to_string()),
                rule: Some(rule),
            });
        }
    }

    /// Runs the language-aware normalizer over `input` into `out`, returning substitutions.
    ///
    /// Every decision (quote direction, prime vs quote, collapsed space) is made on the text as
    /// the full pass would see it, whatever rules are enabled. A disabled rule then only puts the
    /// source characters back. So a subset never makes a choice that the full pass would not, and
    /// running subsets one after another lands on the full pass's result.
    fn smarten(&mut self, input: &str, out: &mut String) -> usize {
        let mut st = LeafState::default();
        let mut subs = 0usize;
        let mut pos = 0usize;
        while pos < input.len() {
            // URL spans (`http://...`, `https://...`, `www....`) are copied untouched so dashes,
            // ellipses, and apostrophes inside links are never corrupted.
            let (prose_end, url) = match find_next_url_span(input, pos) {
                Some((start, end)) => (start, Some((start, end))),
                None => (input.len(), None),
            };
            if prose_end > pos {
                subs += self.prose(&input[pos..prose_end], out, &mut st);
            }
            match url {
                Some((start, end)) => {
                    let link = &input[start..end];
                    out.push_str(link);
                    self.literal(link);
                    st.last = link.chars().next_back();
                    pos = end;
                }
                None => break,
            }
        }
        subs
    }

    fn prose(&mut self, input: &str, out: &mut String, st: &mut LeafState) -> usize {
        let units = pre_pass_units(input);
        let chars: Vec<char> = units.iter().map(|u| u.ch).collect();
        let (open_dq, close_dq) = (self.open_dq, self.close_dq);
        let mut subs = 0usize;

        for (i, unit) in units.iter().enumerate() {
            let ch = chars[i];
            let prev = i.checked_sub(1).map(|p| chars[p]);
            let next = chars.get(i + 1).copied();
            let rest = &chars[i + 1..];

            let outcome = match ch {
                // Fix stray curly quote trapped inside an English contraction (e.g. `Person“s` ->
                // `Person’s`), ONLY when the trailing word is a real contraction suffix (`s`, `t`,
                // `d`, `m`, `re`, `ve`, `ll`), so malformed titles like `Mysterious”Philosopher”`
                // stay idempotent instead of degrading.
                '“' | '”'
                    if prev.is_some_and(|c| c.is_ascii_alphabetic())
                        && is_contraction_suffix(rest) =>
                {
                    Outcome::Sub(SmartRule::SingleQuotes, '’')
                }
                '“' => {
                    st.double_open = close_dq != '“';
                    Outcome::Keep
                }
                '”' | '»' => {
                    st.double_open = false;
                    Outcome::Keep
                }
                '«' | '„' => {
                    st.double_open = true;
                    Outcome::Keep
                }
                '‘' => {
                    st.single_open = true;
                    Outcome::Keep
                }
                '’' => {
                    st.single_open = false;
                    Outcome::Keep
                }
                '"' => {
                    if prev.is_some_and(is_hebrew_letter) && next.is_some_and(is_hebrew_letter) {
                        // Hebrew acronym gershayim (e.g. צה"ל -> צה״ל).
                        Outcome::Sub(SmartRule::Hebrew, '\u{05F4}')
                    } else if !st.double_open
                        && is_measurement_base(prev)
                        && !next.is_some_and(char::is_alphanumeric)
                    {
                        Outcome::Sub(SmartRule::Primes, '″')
                    } else {
                        let next_closes = next.is_none_or(|n| {
                            n.is_whitespace()
                                || matches!(
                                    n,
                                    '.' | ','
                                        | ';'
                                        | ':'
                                        | '!'
                                        | '?'
                                        | ')'
                                        | ']'
                                        | '」'
                                        | '』'
                                        | '、'
                                        | '。'
                                )
                        });
                        let open = !next_closes
                            && prev.is_none_or(|p| {
                                p.is_whitespace()
                                    || is_cjk_open_boundary(p)
                                    || matches!(
                                        p,
                                        '(' | '[' | '{' | '—' | '–' | '‘' | ':' | '=' | '/'
                                    )
                                    || (!p.is_alphanumeric()
                                        && !matches!(
                                            p,
                                            '.' | ','
                                                | ';'
                                                | '!'
                                                | '?'
                                                | ')'
                                                | ']'
                                                | '}'
                                                | '’'
                                                | '”'
                                        ))
                            });
                        st.double_open = open;
                        Outcome::Sub(
                            SmartRule::DoubleQuotes,
                            if open { open_dq } else { close_dq },
                        )
                    }
                }
                '\'' => {
                    let is_compound_measurement = is_measurement_base(prev)
                        && next.is_some_and(|n| n.is_ascii_digit())
                        && rest
                            .iter()
                            .find(|c| !c.is_ascii_digit())
                            .is_some_and(|&c| matches!(c, '"' | '″'));
                    if is_measurement_base(prev)
                        && (!next.is_some_and(char::is_alphanumeric) || is_compound_measurement)
                    {
                        Outcome::Sub(SmartRule::Primes, '′')
                    } else if !st.single_open && prev.is_some_and(is_hebrew_letter) {
                        // Hebrew abbreviation / letter geresh (e.g. ר' -> ר׳, ג' -> ג׳).
                        Outcome::Sub(SmartRule::Hebrew, '\u{05F3}')
                    } else {
                        let open_pos = prev.is_none_or(|p| {
                            p.is_whitespace()
                                || is_cjk_open_boundary(p)
                                || matches!(p, '(' | '[' | '{' | '—' | '–' | '“' | '«' | '„')
                        });
                        if open_pos && is_leading_elision(rest) {
                            Outcome::Sub(SmartRule::SingleQuotes, '’')
                        } else if open_pos {
                            st.single_open = true;
                            Outcome::Sub(SmartRule::SingleQuotes, '‘')
                        } else {
                            st.single_open = false;
                            Outcome::Sub(SmartRule::SingleQuotes, '’')
                        }
                    }
                }
                ' ' if st.last == Some(' ') => Outcome::Drop(SmartRule::Spaces),
                _ => Outcome::Keep,
            };

            // What the full pass emits, which drives the next decisions.
            match outcome {
                Outcome::Sub(_, c) => st.last = Some(c),
                Outcome::Keep => st.last = Some(ch),
                Outcome::Drop(_) => {}
            }

            // What this pass emits: the latest enabled stage, else the source characters.
            let src = &input[unit.src.clone()];
            let mut buf = [0u8; 4];
            let emitted: Option<(&str, SmartRule)> = match outcome {
                Outcome::Sub(rule, c) if self.rules.has(rule) => {
                    Some((c.encode_utf8(&mut buf), rule))
                }
                Outcome::Drop(rule) if self.rules.has(rule) => Some(("", rule)),
                _ => match unit.pre {
                    Some(rule) if self.rules.has(rule) => Some((ch.encode_utf8(&mut buf), rule)),
                    _ => None,
                },
            };
            match emitted {
                Some((text, rule)) if text != src => {
                    out.push_str(text);
                    self.record(src, text, rule);
                    subs += 1;
                }
                _ => {
                    out.push_str(src);
                    if let Some(trace) = self.trace.as_mut() {
                        push_same(trace, src);
                    }
                }
            }
        }
        subs
    }
}

#[derive(Default)]
struct LeafState {
    double_open: bool,
    single_open: bool,
    /// Last character the full pass emitted in this leaf.
    last: Option<char>,
}

enum Outcome {
    Keep,
    Sub(SmartRule, char),
    Drop(SmartRule),
}

/// A character of the text as the character pass sees it, with the source bytes it came from
/// and the rule of the pre-pass that produced it (`...`, `--`, `---`, `''`).
struct Unit {
    src: std::ops::Range<usize>,
    ch: char,
    pre: Option<SmartRule>,
}

fn pre_pass_units(input: &str) -> Vec<Unit> {
    let cs: Vec<(usize, char)> = input.char_indices().collect();
    let end_of = |k: usize| cs.get(k).map_or(input.len(), |&(b, _)| b);
    let mut units = Vec::with_capacity(cs.len());
    let mut k = 0usize;
    while k < cs.len() {
        let (b, c) = cs[k];
        let at = |o: usize| cs.get(k + o).map(|&(_, c)| c);
        let (len, ch, pre) = match c {
            '.' => {
                let run = cs[k..].iter().take_while(|&&(_, c)| c == '.').count();
                if run == 3 {
                    (3, '…', Some(SmartRule::Ellipsis))
                } else {
                    // Keep 4+ dot leaders (e.g. Arabic poetry dividers) as plain dots.
                    for j in 0..run {
                        units.push(Unit {
                            src: cs[k + j].0..end_of(k + j + 1),
                            ch: '.',
                            pre: None,
                        });
                    }
                    k += run;
                    continue;
                }
            }
            '-' if at(1) == Some('-') && at(2) == Some('-') => (3, '—', Some(SmartRule::Dashes)),
            '-' if at(1) == Some('-') => (2, '—', Some(SmartRule::Dashes)),
            '\'' if at(1) == Some('\'') => (2, '"', Some(SmartRule::DoubleQuotes)),
            _ => (1, c, None),
        };
        units.push(Unit {
            src: b..end_of(k + len),
            ch,
            pre,
        });
        k += len;
    }
    units
}

fn push_same(trace: &mut Vec<DiffSegment>, text: &str) {
    if text.is_empty() {
        return;
    }
    match trace.last_mut() {
        Some(last) if last.after.is_none() => last.text.push_str(text),
        _ => trace.push(DiffSegment {
            text: text.to_string(),
            after: None,
            rule: None,
        }),
    }
}

/// Smartens every text leaf of `block`, visiting them in `Block::plain_text` order so a traced
/// sample reads like the Text view. Returns the substitution count.
fn smarten_block(block: &mut Block, pass: &mut SmartPass) -> usize {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => smarten_inlines(inlines, pass),
        Block::SceneBreak => 0,
        Block::BlockQuote(blocks) => {
            let mut n = 0;
            for (idx, b) in blocks.iter_mut().enumerate() {
                if idx > 0 {
                    pass.literal("\n");
                }
                n += smarten_block(b, pass);
            }
            n
        }
        Block::List { ordered, items } => {
            let mut n = 0;
            for (idx, item) in items.iter_mut().enumerate() {
                if idx > 0 {
                    pass.literal("\n");
                }
                if *ordered {
                    pass.literal(&format!("{}. ", idx + 1));
                } else {
                    pass.literal("• ");
                }
                n += smarten_inlines(item, pass);
            }
            n
        }
        Block::Table { headers, rows } => {
            let row_n = |cells: &mut [Vec<Inline>], pass: &mut SmartPass| {
                let mut n = 0;
                for (ci, cell) in cells.iter_mut().enumerate() {
                    if ci > 0 {
                        pass.literal(" | ");
                    }
                    n += smarten_inlines(cell, pass);
                }
                n
            };
            let mut n = 0;
            if !headers.is_empty() {
                n += row_n(headers, pass);
                if !rows.is_empty() {
                    pass.literal("\n");
                }
            }
            for (ri, row) in rows.iter_mut().enumerate() {
                if ri > 0 {
                    pass.literal("\n");
                }
                n += row_n(row, pass);
            }
            n
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            pass.literal(&format!("[Image: {}]", asset_id.0));
            if let Some(c) = caption {
                pass.literal(" — ");
                pass.leaf(c)
            } else {
                if !alt.is_empty() {
                    pass.literal(&format!(" (alt: {alt})"));
                }
                0
            }
        }
    }
}

fn smarten_inlines(inlines: &mut [Inline], pass: &mut SmartPass) -> usize {
    inlines.iter_mut().map(|i| smarten_inline(i, pass)).sum()
}

fn smarten_inline(inline: &mut Inline, pass: &mut SmartPass) -> usize {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => pass.leaf(s),
        Inline::Emphasis(children) | Inline::Strong(children) => smarten_inlines(children, pass),
        Inline::Footnote(children) => {
            pass.literal(" [");
            let n = smarten_inlines(children, pass);
            pass.literal("]");
            n
        }
        Inline::Ruby { base, .. } => {
            pass.literal(base);
            0
        }
        Inline::LineBreak => {
            pass.literal(" ");
            0
        }
    }
}

fn quote_pair_for_lang(lang: Option<&str>) -> (char, char) {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match primary.as_str() {
        "el" | "ell" | "gre" | "ar" | "ara" | "fa" | "fas" | "per" | "fr" | "fra" | "fre"
        | "ru" | "rus" => ('«', '»'),
        "pl" | "pol" => ('„', '”'),
        "de" | "deu" | "ger" | "cs" | "ces" | "cze" | "sk" | "slk" | "slo" => ('„', '“'),
        _ => ('“', '”'),
    }
}

fn is_hebrew_letter(ch: char) -> bool {
    matches!(ch as u32, 0x05D0..=0x05EA)
}

fn is_cjk_open_boundary(ch: char) -> bool {
    matches!(
        ch,
        '「' | '『' | '（' | '【' | '〈' | '《' | '〔' | '、' | '。' | '：' | '；' | '・'
    )
}

/// Craft smart-typography normalizer (default English/Latin quote style).
/// - Converts `--`/`---` → `—` and exact `...` → `…` (leaving URLs and 4+ dot leaders untouched)
/// - Converts doubled ASCII apostrophes `''` → `"` before curling
/// - Preserves measurements after digits (`12"` → `12″`, `5'` → `5′`, `5'11"` → `5′11″`)
/// - Converts Hebrew acronym quotes (`צה"ל` → `צה״ל`) and geresh (`ר'` → `ר׳`) cleanly
/// - Recognizes leading elision apostrophes (`'90s`, `'tis`, `'twas`, `'twixt`, `'em`, `'n'`, `'til`, `'cause`)
/// - Fixes stray curly quotes inside contractions (`Person“s` → `Person’s`)
/// - Guaranteed idempotent: `smarten_text(&smarten_text(s)) == smarten_text(s)`
pub fn smarten_text(input: &str) -> String {
    smarten_text_for_lang(input, None)
}

/// Language-aware craft smart-typography normalizer (`«»` for Greek/Arabic/French/Russian,
/// `„”` for Polish, `„“` for German/Czech/Slovak, `“”` default, Hebrew gershayim/geresh).
pub fn smarten_text_for_lang(input: &str, lang: Option<&str>) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    SmartPass::new(lang, RuleMask::ALL).smarten(input, &mut out);
    out
}

fn find_next_url_span(s: &str, from: usize) -> Option<(usize, usize)> {
    let tail = &s[from..];
    let mut best: Option<usize> = None;
    for prefix in ["https://", "http://", "www."] {
        if let Some(rel) = tail.find(prefix) {
            let abs = from + rel;
            // Require start of string or non-alphanumeric boundary before URL prefix.
            let boundary_ok = abs == 0
                || s[..abs]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_alphanumeric());
            if boundary_ok && best.is_none_or(|b| abs < b) {
                best = Some(abs);
            }
        }
    }
    let start = best?;
    let mut end = start;
    for (rel, ch) in s[start..].char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '“' | '”' | ')' | ']' | '}') {
            break;
        }
        end = start + rel + ch.len_utf8();
    }
    // Trim trailing sentence punctuation (`.`, `,`, `;`, `!`, `?`) outside the URL.
    while end > start {
        let last = s[start..end].chars().next_back()?;
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > start).then_some((start, end))
}

fn is_measurement_base(prev: Option<char>) -> bool {
    prev.is_some_and(|c| {
        c.is_ascii_digit() || matches!(c, '½' | '¼' | '¾' | '⅓' | '⅔' | '⅛' | '⅜' | '⅝' | '⅞')
    })
}

fn is_contraction_suffix(rest: &[char]) -> bool {
    let word: String = rest.iter().take_while(|c| c.is_alphabetic()).collect();
    matches!(
        word.to_ascii_lowercase().as_str(),
        "s" | "t" | "d" | "m" | "re" | "ve" | "ll"
    )
}

fn is_leading_elision(rest: &[char]) -> bool {
    // Decades / years: `'90s`, `'05`
    if rest.len() >= 2 && rest[0].is_ascii_digit() && rest[1].is_ascii_digit() {
        return true;
    }
    // Common English leading-apostrophe elisions: `'tis`, `'twas`, `'twixt`, `'em`, `'til`, `'cause`, `'round`, `'n'`
    let word: String = rest.iter().take_while(|c| c.is_alphabetic()).collect();
    let low = word.to_ascii_lowercase();
    if low == "n" && rest.get(1) == Some(&'\'') {
        return true;
    }
    matches!(
        low.as_str(),
        "tis"
            | "twas"
            | "twere"
            | "twill"
            | "twould"
            | "twixt"
            | "gainst"
            | "mongst"
            | "bove"
            | "fore"
            | "mid"
            | "midst"
            | "scuse"
            | "spec"
            | "em"
            | "til"
            | "cause"
            | "round"
            | "neath"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact() -> ReplaceOptions {
        ReplaceOptions {
            case_sensitive: true,
            include_titles: false,
            whole_word: false,
            samples: SampleWindow::default(),
        }
    }

    fn folded() -> ReplaceOptions {
        ReplaceOptions {
            case_sensitive: false,
            ..exact()
        }
    }

    #[test]
    fn smarten_fixes_quotes_measurements_elisions_and_is_idempotent() {
        assert_eq!(
            smarten_text("An Ordinary Person“s Daily Life -- \"hello\"..."),
            "An Ordinary Person’s Daily Life — “hello”…"
        );
        assert_eq!(
            smarten_text(r#"Cut 12" x 5' 6" board"#),
            "Cut 12″ x 5′ 6″ board"
        );
        assert_eq!(
            smarten_text("'90s rock 'n' roll, 'tis 'em"),
            "’90s rock ’n’ roll, ’tis ’em"
        );
        assert_eq!(smarten_text("''But wait''"), "“But wait”");
        assert_eq!(smarten_text("\"1999\""), "“1999”");
        assert_eq!(
            smarten_text("In \"1999\" we cut 12\" boards"),
            "In “1999” we cut 12″ boards"
        );
        assert_eq!(
            smarten_text("He is 5'11\" and ran 1'30\"."),
            "He is 5′11″ and ran 1′30″."
        );
        assert_eq!(
            smarten_text("key=\"val\" and ★\"star\""),
            "key=“val” and ★“star”"
        );
        assert_eq!(
            smarten_text("See https://example.com/a--b/it's...ok -- \"nice\"."),
            "See https://example.com/a--b/it's...ok — “nice”."
        );

        // Strict idempotency on tricky / already-malformed inputs
        for sample in [
            "The Mysterious\"Philosopher\"",
            "29:\"Jobs\"",
            "\"1999\"",
            "He is 5'11\" and ran 1'30\"",
            "key=\"val\" and ★\"star\"",
            "See https://example.com/a--b/it's...ok -- \"nice\".",
            "Cut 12\" x 5' 6\" board -- '90s 'tis ''hello''...",
            "An Ordinary Person“s Daily Life",
        ] {
            let once = smarten_text(sample);
            let twice = smarten_text(&once);
            assert_eq!(once, twice, "smarten_text not idempotent on: {sample}");
        }
    }

    #[test]
    fn replace_matches_across_emphasis_and_linebreak_boundaries() {
        let mut blk = Block::Paragraph(vec![
            Inline::Text("White Pigskin.—".into()),
            Inline::Emphasis(vec![Inline::Text("Basle".into())]),
            Inline::Text(", 1512.".into()),
        ]);
        assert_eq!(blk.plain_text(), "White Pigskin.—Basle, 1512.");
        let n = replace_in_block(&mut blk, "—Basle, 1512", "—BASLE, 1512", &exact());
        assert_eq!(n, 1);
        assert_eq!(blk.plain_text(), "White Pigskin.—BASLE, 1512.");

        // Double-space spanning Text(" ") + LineBreak must match just like read_chapter shows.
        let mut lb_blk = Block::Paragraph(vec![
            Inline::Text("SERIES ".into()),
            Inline::LineBreak,
            Inline::Text("OF BOOKS".into()),
        ]);
        assert_eq!(lb_blk.plain_text(), "SERIES  OF BOOKS");
        assert_eq!(replace_in_block(&mut lb_blk, "  ", " ", &exact()), 1);
        assert_eq!(lb_blk.plain_text(), "SERIES OF BOOKS");
    }

    #[test]
    fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
        let mut tricky = "İİK hello HELLO".to_string();
        let _ = replace_in_string(&mut tricky, "i", "X", &folded());
        let replaced = replace_in_string(&mut tricky, "hello", "world", &folded());
        assert_eq!(replaced, 2);
        assert!(tricky.ends_with("world world"));
    }

    #[test]
    fn edit_block_preserves_ruby_on_noop_and_targeted_edits_and_warns_on_overlap() {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "一".into(),
                blocks: vec![Block::Paragraph(vec![
                    Inline::Ruby {
                        base: "吾輩".into(),
                        annotation: "わがはい".into(),
                    },
                    Inline::Text("は".into()),
                    Inline::Ruby {
                        base: "猫".into(),
                        annotation: "ねこ".into(),
                    },
                    Inline::Text("である。誤字あり。".into()),
                ])],
                children: Vec::new(),
            }],
            ..Default::default()
        };

        // 1. No-op edit returns changed = false and keeps every Inline::Ruby intact.
        let noop =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。誤字あり。".into()).unwrap();
        assert!(!noop.changed);
        assert!(noop.warnings.is_empty());
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines
                .iter()
                .filter(|i| matches!(i, Inline::Ruby { .. }))
                .count(),
            2
        );

        // 2. Fixing a typo outside the ruby spans preserves BOTH Inline::Ruby nodes!
        let typo =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。修正済み。".into()).unwrap();
        assert!(typo.changed);
        assert!(typo.warnings.is_empty());
        assert_eq!(
            work.tree[0].blocks[0].plain_text(),
            "吾輩は猫である。修正済み。"
        );
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines
                .iter()
                .filter(|i| matches!(i, Inline::Ruby { .. }))
                .count(),
            2,
            "untouched ruby annotations must survive typo edit: {inlines:?}"
        );

        // 3. Overwriting directly across ONE ruby span keeps the OTHER ruby and emits a clear warning.
        let overwrite =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は犬である。修正済み。".into()).unwrap();
        assert!(overwrite.changed);
        assert_eq!(overwrite.warnings.len(), 1);
        assert!(overwrite.warnings[0].contains("1 ruby/furigana"));
        assert_eq!(
            work.tree[0].blocks[0].plain_text(),
            "吾輩は犬である。修正済み。"
        );
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
        )));
    }

    #[test]
    fn smarten_text_for_lang_handles_greek_polish_hebrew_japanese_twixt_and_dot_leaders() {
        // Greek / Arabic / French / Russian use guillemets.
        assert_eq!(
            smarten_text_for_lang("Είπε \"καλημέρα\" σήμερα.", Some("el")),
            "Είπε «καλημέρα» σήμερα."
        );
        assert_eq!(
            smarten_text_for_lang("قال \"مرحبا\" اليوم.", Some("ar")),
            "قال «مرحبا» اليوم."
        );
        // Polish uses „…”; German uses „…“.
        assert_eq!(
            smarten_text_for_lang("Powiedział \"cześć\".", Some("pl")),
            "Powiedział „cześć”."
        );
        assert_eq!(
            smarten_text_for_lang("Er sagte \"Hallo\".", Some("de")),
            "Er sagte „Hallo“."
        );
        // Hebrew acronyms get gershayim (U+05F4) and abbreviations get geresh (U+05F3).
        assert_eq!(
            smarten_text_for_lang("צה\"ל ור' יוסף אמרו \"שלום\".", Some("he")),
            "צה\u{05F4}ל ור\u{05F3} יוסף אמרו “שלום”."
        );
        // Japanese CJK opening boundaries curl opening single quotes properly.
        assert_eq!(
            smarten_text_for_lang("「'き'」、'x' ... --", Some("ja")),
            "「‘き’」、‘x’ … —"
        );
        // Leading elision `'twixt` gets right apostrophe.
        assert_eq!(
            smarten_text("many a slip 'twixt the cup and the lip"),
            "many a slip ’twixt the cup and the lip"
        );
        // 8-dot Arabic poem separator is NOT turned into mixed `……..`, while exact `...` -> `…`.
        assert_eq!(
            smarten_text_for_lang("رسا ........ وناد ...", Some("ar")),
            "رسا ........ وناد …"
        );

        // Strict idempotency across all language variants.
        for (lang, sample) in [
            (Some("el"), "Είπε \"καλημέρα\"..."),
            (Some("ar"), "قال \"مرحبا\" ........ وناد ..."),
            (Some("pl"), "Powiedział \"cześć\" -- 'twixt"),
            (Some("de"), "Er sagte \"Hallo\"..."),
            (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\""),
            (Some("ja"), "「'き'」、'x' ... --"),
        ] {
            let once = smarten_text_for_lang(sample, lang);
            let twice = smarten_text_for_lang(&once, lang);
            assert_eq!(once, twice, "not idempotent for lang={lang:?}: {sample}");
        }
    }

    fn smarten_with(input: &str, lang: Option<&str>, rules: &[SmartRule]) -> String {
        let mut out = String::new();
        SmartPass::new(lang, RuleMask::from_rules(Some(rules))).smarten(input, &mut out);
        out
    }

    /// Prose where no two quote marks touch and no quote is glued to a link: here every way of
    /// splitting the rules into passes must land on the all-rules result. Touching quotes (a
    /// `'` right after `"`) and a quote glued to a URL are decided from their raw neighbours,
    /// so a pass that curls one of them first can change how the other reads later.
    const PROSE: &[(Option<&str>, &str)] = &[
        (None, "An Ordinary Person“s Daily Life -- \"hello\"..."),
        (
            None,
            "Cut 12\" x 5' 6\" board -- '90s rock 'n' roll, 'tis 'em",
        ),
        (None, "''But wait,'' he said..."),
        (
            None,
            "In \"1999\" we cut 12\" boards; he is 5'11\" and ran 1'30\".",
        ),
        (None, "She said -- \"it's 'fine' ...\"  really,   truly."),
        (None, "See https://example.com/a--b/it's...ok -- \"nice\"."),
        (Some("de"), "Er sagte \"Hallo\" -- und 'ja' ... 5' 6\""),
        (Some("fr"), "Il a dit \"bonjour\"... -- c'est 'bien'"),
        (Some("pl"), "Powiedział \"cześć\" -- 'twixt..."),
        (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\" -- 12\""),
        (Some("ja"), "「'き'」、'x' ... --"),
    ];

    #[test]
    fn smart_rule_subsets_are_idempotent_and_compose_to_the_all_rules_result() {
        let all = SmartRule::ALL;
        for &(lang, sample) in PROSE {
            let full = smarten_text_for_lang(sample, lang);
            assert_eq!(
                smarten_with(sample, lang, &all),
                full,
                "explicit all != default"
            );

            // One rule at a time, forwards and backwards.
            for order in [all.to_vec(), all.iter().rev().copied().collect()] {
                let mut text = sample.to_string();
                for rule in order {
                    let once = smarten_with(&text, lang, &[rule]);
                    assert_eq!(
                        smarten_with(&once, lang, &[rule]),
                        once,
                        "{rule:?} not idempotent on {sample:?} ({lang:?})"
                    );
                    text = once;
                }
                assert_eq!(
                    text, full,
                    "rule-by-rule != all rules on {sample:?} ({lang:?})"
                );
            }

            // Every two-pass split of the rules, in both orders.
            for mask in 1u8..0x7f {
                let a: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() != 0).collect();
                let b: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() == 0).collect();
                for (first, second) in [(&a, &b), (&b, &a)] {
                    let once = smarten_with(sample, lang, first);
                    assert_eq!(
                        smarten_with(&once, lang, first),
                        once,
                        "{first:?} not idempotent"
                    );
                    assert_eq!(
                        smarten_with(&once, lang, second),
                        full,
                        "{first:?} then {second:?} != all rules on {sample:?} ({lang:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn a_disabled_rule_keeps_its_source_text_but_not_its_decisions() {
        // Quotes off: the mark after 1999 is still read as the closing quote, so it stays `"`.
        assert_eq!(
            smarten_with("In \"1999\" we cut 12\" boards", None, &[SmartRule::Primes]),
            "In \"1999\" we cut 12″ boards"
        );
        // Dashes off: the quote after `--` still opens, as it does after `—`.
        assert_eq!(
            smarten_with("--'hello'", None, &[SmartRule::SingleQuotes]),
            "--‘hello’"
        );
        // `''` with double quotes off but primes on: `5''` still becomes a prime.
        assert_eq!(smarten_with("5''", None, &[SmartRule::Primes]), "5″");
        assert_eq!(smarten_with("a  b -- c", None, &[]), "a  b -- c");
    }

    #[test]
    fn whole_word_matching_respects_word_edges_and_unicode() {
        let ranges = |s: &str, f: &str, cs: bool| find_match_char_ranges(s, f, cs, true);
        assert_eq!(
            ranges("cat catalog bobcat cat.", "cat", true),
            vec![(0, 3), (19, 22)]
        );
        assert_eq!(
            ranges("Café café cafés", "CAFÉ", false),
            vec![(0, 4), (5, 9)]
        );
        // A needle edge that is not a word character needs no boundary on that side.
        assert_eq!(ranges("a--b", "--", true), vec![(1, 3)]);
        assert_eq!(ranges("xcat cat", "cat", true), vec![(5, 8)]);
        let mut s = "the theme of the day".to_string();
        let opts = ReplaceOptions {
            whole_word: true,
            ..exact()
        };
        assert_eq!(replace_in_string(&mut s, "the", "a", &opts), 2);
        assert_eq!(s, "a theme of a day");
    }

    #[test]
    fn samples_show_every_change_in_word_aligned_context() {
        let long = "word ".repeat(40);
        let text = format!("{long}\"first\" {long}-- last {long}");
        let mut pass = SmartPass::new(None, RuleMask::ALL);
        pass.write = false;
        pass.begin(true);
        let mut leaf = text.clone();
        let n = pass.leaf(&mut leaf);
        assert_eq!(leaf, text, "a dry pass must not write");
        assert_eq!(n, 3);
        let (rules, segs) = pass.finish();
        assert_eq!(rules, vec![SmartRule::Dashes, SmartRule::DoubleQuotes]);
        let sample = sample_from_segments(NodeId(1), Some(0), n, rules, segs.unwrap());
        assert!(sample.before.starts_with("… word"), "{}", sample.before);
        assert!(sample.before.ends_with("word …"), "{}", sample.before);
        assert!(sample.after.contains("“first”") && sample.after.contains("— last"));
        assert_eq!(
            sample.segments.iter().filter(|s| s.after.is_some()).count(),
            3
        );
        assert!(sample.before.chars().count() < text.chars().count() / 2);
    }
}
