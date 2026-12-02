pub mod markup;
pub mod replace;
pub mod smarten;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::model::is_auto_excluded_boilerplate;
use crate::model::{
    AssetId, Block, Caption, ImageSpec, Inline, NodeId, NodeKind, TextAlign, Work,
    image_source_caption, is_cover_title,
};

pub use markup::{
    MAX_MARKUP_BYTES, MAX_MARKUP_DEPTH, format_inlines_markup, normalize_inlines,
    parse_inlines_markup,
};
pub use replace::{
    DiffSegment, MAX_SAMPLE_LIMIT, NodeMatchCount, ReplaceOptions, ReplaceReport, SampleWindow,
    TypographyDiffSample, replace_text,
};
pub use smarten::{
    NodeTypographyCount, SmartRule, SmartTypographyOptions, TypographyCleanReport,
    apply_smart_typography, smarten_text, smarten_text_for_lang,
};

/// Representation format for reading or editing block text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EditBlockResult {
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterView {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub word_count: usize,
    pub total_blocks: usize,
    pub blocks: Vec<ReadableBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BoilerplateCandidate {
    pub node_id: NodeId,
    pub title: String,
    pub kind: NodeKind,
    pub word_count: usize,
    pub reason: String,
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
            build_readable_block(b, index, &node.blocks, image_overrides, options)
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

fn build_readable_block(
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
        Block::BlockQuote(inner) => {
            children = (options.include_inlines || want_markup).then(|| {
                inner
                    .iter()
                    .enumerate()
                    .map(|(ci, child)| {
                        build_readable_block(child, ci, inner, image_overrides, options)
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

    let (asset_id, caption, alt) = match b {
        Block::Image { asset_id, alt, .. } => {
            let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
            let caption = spec
                .resolve_caption(image_source_caption(siblings, index))
                .and_then(|c| match c {
                    Caption::Text(text) => Some(text.trim().to_string()),
                    Caption::Paired(_) => None,
                });
            (
                Some(asset_id.clone()),
                caption,
                (!alt.is_empty()).then(|| alt.clone()),
            )
        }
        _ => (None, None, None),
    };

    ReadableBlock {
        index,
        kind,
        text: b.plain_text(),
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
    edit_block_text_with_detail(work, node_id, block_index, new_text, format, align_patch)
        .map(|(res, _)| res)
}

/// Internal variant returning `(result, text_changed)` so session undo history can label
/// alignment-only edits `"edit_block_align"` even when `new_text` matches the existing text.
pub(crate) fn edit_block_text_with_detail(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: Option<String>,
    format: TextFormat,
    align_patch: Option<BlockAlignPatch>,
) -> Result<(EditBlockResult, bool), String> {
    if new_text.is_none() && align_patch.is_none() {
        return Err("edit_block requires at least one of 'new_text' or 'align'".into());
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
    let block = node
        .blocks
        .get_mut(block_index)
        .ok_or_else(|| format!("block index {block_index} out of bounds"))?;

    match block {
        Block::Paragraph {
            content: inlines,
            align,
        }
        | Block::Heading {
            content: inlines,
            align,
            ..
        } => {
            let mut text_changed = false;
            let mut align_changed = false;
            let mut warnings = Vec::new();

            if let Some(next_text) = new_text {
                if next_text.len() > MAX_MARKUP_BYTES {
                    return Err(format!(
                        "block text exceeds maximum size of {MAX_MARKUP_BYTES} bytes"
                    ));
                }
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
                        let old_plain = plain_text_of_inlines(inlines);
                        if next_text != old_plain {
                            warnings =
                                splice_inlines_preserving_structure(inlines, &old_plain, &next_text);
                            text_changed = true;
                        }
                    }
                }
            }

            if let Some(patch) = align_patch {
                let next_align = patch.into_option();
                if *align != next_align {
                    *align = next_align;
                    align_changed = true;
                }
            }

            Ok((
                EditBlockResult {
                    changed: text_changed || align_changed,
                    warnings,
                },
                text_changed,
            ))
        }
        Block::Image { caption, .. } => {
            if align_patch.is_some() {
                return Err(
                    "cannot set text alignment on an image block; use configure_image alignment instead"
                        .into(),
                );
            }
            if format == TextFormat::Markup {
                return Err(
                    "image captions are plain text and do not accept format 'markup'".into(),
                );
            }
            let next_text = new_text.ok_or_else(|| {
                "missing required string field 'new_text' for image caption edit".to_string()
            })?;
            if next_text.len() > MAX_MARKUP_BYTES {
                return Err(format!(
                    "image caption exceeds maximum size of {MAX_MARKUP_BYTES} bytes"
                ));
            }
            let next = if next_text.trim().is_empty() {
                None
            } else {
                Some(next_text)
            };
            if *caption == next {
                return Ok((
                    EditBlockResult {
                        changed: false,
                        warnings: Vec::new(),
                    },
                    false,
                ));
            }
            *caption = next;
            Ok((
                EditBlockResult {
                    changed: true,
                    warnings: Vec::new(),
                },
                true,
            ))
        }
        _ => Err(
            "cannot edit text or alignment on a scene_break, list, table, or nested blockquote directly"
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

struct TextHunk {
    old_start: usize,
    old_end: usize,
    replacement: String,
}

#[derive(Default)]
struct SpliceLoss {
    lost_ruby: usize,
    lost_footnotes: usize,
    lost_formatting: usize,
}

/// Tokenizes `chars` into contiguous word/whitespace/punctuation/CJK spans (as char index ranges)
/// so multi-point edits produce tight, independent hunks around untouched formatting runs.
fn tokenize_chars(chars: &[char]) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let start = i;
        if ch.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
        } else if is_word_token_char(ch) {
            while i < chars.len() && is_word_token_char(chars[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
        tokens.push((start, i));
    }
    tokens
}

fn is_word_token_char(ch: char) -> bool {
    if !ch.is_alphanumeric() {
        return false;
    }
    let cp = ch as u32;
    // Split CJK ideographs/kana individually so Japanese/Chinese edits split cleanly around ruby.
    !matches!(
        cp,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

#[derive(Clone, Copy)]
enum DiffOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// Computes non-overlapping, strictly ordered character-level replacement hunks between
/// `old_chars` and `new_chars` using outer prefix/suffix trimming + bounded Myers token diff
/// (`D <= 128`) + inner per-hunk char prefix/suffix trimming.
fn compute_diff_hunks(old_chars: &[char], new_chars: &[char]) -> Vec<TextHunk> {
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

    let old_mid = &old_chars[prefix..old_chars.len() - suffix];
    let new_mid = &new_chars[prefix..new_chars.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }

    let fallback = || {
        vec![TextHunk {
            old_start: prefix,
            old_end: old_chars.len() - suffix,
            replacement: new_mid.iter().collect(),
        }]
    };

    if old_mid.is_empty() || new_mid.is_empty() {
        return fallback();
    }

    let a_toks = tokenize_chars(old_mid);
    let b_toks = tokenize_chars(new_mid);
    let n = a_toks.len();
    let m = b_toks.len();
    if n <= 1 || m <= 1 {
        return fallback();
    }

    let max_d = 128usize.min(n + m);
    let offset = max_d as isize;
    let mut v = vec![0isize; 2 * max_d + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found_d: Option<usize> = None;

    let tok_eq = |ai: usize, bi: usize| -> bool {
        let (as0, ae0) = a_toks[ai];
        let (bs0, be0) = b_toks[bi];
        old_mid[as0..ae0] == new_mid[bs0..be0]
    };

    for d in 0..=max_d {
        let d_i = d as isize;
        let mut k = -d_i;
        while k <= d_i {
            let idx = (k + offset) as usize;
            let mut x = if d == 0 {
                0
            } else if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x >= 0
                && y >= 0
                && (x as usize) < n
                && (y as usize) < m
                && tok_eq(x as usize, y as usize)
            {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x == n as isize && y == m as isize {
                trace.push(v[max_d - d..=max_d + d].to_vec());
                found_d = Some(d);
                break;
            }
            k += 2;
        }
        if found_d.is_some() {
            break;
        }
        trace.push(v[max_d - d..=max_d + d].to_vec());
    }

    let Some(final_d) = found_d else {
        return fallback();
    };

    let mut x = n as isize;
    let mut y = m as isize;
    let mut ops = Vec::with_capacity(n + m);
    for d in (1..=final_d).rev() {
        let prev_v = &trace[d - 1];
        let prev_off = (d - 1) as isize;
        let d_i = d as isize;
        let k = x - y;
        let prev_k = if k == -d_i
            || (k != d_i
                && prev_v[(k - 1 + prev_off) as usize] < prev_v[(k + 1 + prev_off) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = prev_v[(prev_k + prev_off) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(DiffOp::Equal((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            ops.push(DiffOp::Insert(prev_y as usize));
        } else {
            ops.push(DiffOp::Delete(prev_x as usize));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 && y > 0 {
        ops.push(DiffOp::Equal((x - 1) as usize, (y - 1) as usize));
        x -= 1;
        y -= 1;
    }
    ops.reverse();

    // Group Delete/Insert runs into character hunks, never splitting two edits that are only
    // separated by whitespace tokens (which would falsely anchor unrelated rewritten words).
    let is_ws_token = |oa: usize| -> bool {
        let (s, e) = a_toks[oa];
        old_mid[s..e].iter().all(|c| c.is_whitespace())
    };
    let mut hunks = Vec::new();
    let mut ai = 0usize;
    let mut bi = 0usize;
    let mut idx = 0usize;
    while idx < ops.len() {
        match ops[idx] {
            DiffOp::Equal(oa, ob) => {
                ai = oa + 1;
                bi = ob + 1;
                idx += 1;
            }
            DiffOp::Delete(_) | DiffOp::Insert(_) => {
                let old_tok_start = ai;
                let new_tok_start = bi;
                while idx < ops.len() {
                    match ops[idx] {
                        DiffOp::Delete(oa) => {
                            ai = oa + 1;
                            idx += 1;
                        }
                        DiffOp::Insert(ob) => {
                            bi = ob + 1;
                            idx += 1;
                        }
                        DiffOp::Equal(oa, ob) if is_ws_token(oa) => {
                            // Bridge across whitespace-only equal tokens only if another edit
                            // immediately follows (not if the whitespace leads into a real word anchor).
                            let mut look = idx + 1;
                            while look < ops.len()
                                && matches!(ops[look], DiffOp::Equal(la, _) if is_ws_token(la))
                            {
                                look += 1;
                            }
                            if look < ops.len()
                                && matches!(ops[look], DiffOp::Delete(_) | DiffOp::Insert(_))
                            {
                                ai = oa + 1;
                                bi = ob + 1;
                                idx += 1;
                            } else {
                                break;
                            }
                        }
                        DiffOp::Equal(_, _) => break,
                    }
                }
                let old_c_start = if old_tok_start < n {
                    a_toks[old_tok_start].0
                } else {
                    old_mid.len()
                };
                let old_c_end = if ai > old_tok_start {
                    a_toks[ai - 1].1
                } else {
                    old_c_start
                };
                let new_c_start = if new_tok_start < m {
                    b_toks[new_tok_start].0
                } else {
                    new_mid.len()
                };
                let new_c_end = if bi > new_tok_start {
                    b_toks[bi - 1].1
                } else {
                    new_c_start
                };

                // Refine hunk boundaries to character precision inside changed words.
                let os = &old_mid[old_c_start..old_c_end];
                let ns = &new_mid[new_c_start..new_c_end];
                let mut lp = 0usize;
                while lp < os.len() && lp < ns.len() && os[lp] == ns[lp] {
                    lp += 1;
                }
                let mut ls = 0usize;
                while ls + lp < os.len()
                    && ls + lp < ns.len()
                    && os[os.len() - 1 - ls] == ns[ns.len() - 1 - ls]
                {
                    ls += 1;
                }
                let h_old_start = prefix + old_c_start + lp;
                let h_old_end = prefix + old_c_end - ls;
                let replacement: String = ns[lp..ns.len() - ls].iter().collect();
                if h_old_start != h_old_end || !replacement.is_empty() {
                    hunks.push(TextHunk {
                        old_start: h_old_start,
                        old_end: h_old_end,
                        replacement,
                    });
                }
            }
        }
    }

    if hunks.is_empty() { fallback() } else { hunks }
}

/// Applies non-overlapping character diff hunks right-to-left directly inside `inlines`, keeping
/// untouched `Inline::Ruby`, `Emphasis`, `Strong`, `Footnote`, `Superscript`, `Subscript`, and
/// `LineBreak` nodes intact, and warning explicitly when an edit overlaps and flattens any of them.
fn splice_inlines_preserving_structure(
    inlines: &mut Vec<Inline>,
    old_plain: &str,
    new_text: &str,
) -> Vec<String> {
    let old_chars: Vec<char> = old_plain.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let hunks = compute_diff_hunks(&old_chars, &new_chars);

    struct SpliceCtx<'a> {
        old_start: usize,
        old_end: usize,
        replacement: &'a str,
        inserted: bool,
        loss: &'a mut SpliceLoss,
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

            // Pure insertion at the exact end of a non-Text node: absorb only the leading
            // word-extending alphanumeric prefix into trailing `<b>`/`<i>` spans
            // (`<b>quick</b>` + `ly ` -> `<b>quickly</b> `), keeping spaces/punctuation outside.
            if ctx.old_start == ctx.old_end
                && ctx.old_start == node_end
                && !matches!(node, Inline::Text(_))
            {
                let alnum_prefix_len = ctx
                    .replacement
                    .char_indices()
                    .take_while(|(_, ch)| ch.is_alphanumeric())
                    .last()
                    .map(|(i, ch)| i + ch.len_utf8())
                    .unwrap_or(0);
                let extends_styled_word = alnum_prefix_len > 0
                    && matches!(node, Inline::Emphasis(_) | Inline::Strong(_))
                    && {
                        let mut p = String::new();
                        node.plain_text(&mut p);
                        p.chars().next_back().is_some_and(char::is_alphanumeric)
                    };
                if !extends_styled_word {
                    out.push(node);
                    *pos = node_end;
                    continue;
                }
                if alnum_prefix_len < ctx.replacement.len() {
                    let (word_ext, trailing) = ctx.replacement.split_at(alnum_prefix_len);
                    let mut inner_ctx = SpliceCtx {
                        old_start: ctx.old_start,
                        old_end: ctx.old_end,
                        replacement: word_ext,
                        inserted: false,
                        loss: ctx.loss,
                    };
                    match node {
                        Inline::Emphasis(children) => {
                            let next = walk(children, pos, &mut inner_ctx);
                            if !next.is_empty() {
                                out.push(Inline::Emphasis(next));
                            }
                        }
                        Inline::Strong(children) => {
                            let next = walk(children, pos, &mut inner_ctx);
                            if !next.is_empty() {
                                out.push(Inline::Strong(next));
                            }
                        }
                        _ => unreachable!(),
                    }
                    if inner_ctx.inserted {
                        out.push(Inline::Text(trailing.to_string()));
                        ctx.inserted = true;
                    }
                    continue;
                }
            }

            let straddles_boundary = ctx.old_start < node_start || ctx.old_end > node_end;

            match node {
                Inline::Text(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Superscript(s) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Superscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Subscript(s) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Subscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Emphasis(children) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Emphasis(next));
                    }
                }
                Inline::Strong(children) => {
                    if straddles_boundary {
                        ctx.loss.lost_formatting += 1;
                    }
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Strong(next));
                    }
                }
                Inline::Ruby { base, .. } => {
                    ctx.loss.lost_ruby += 1;
                    let next = splice_str(&base, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Footnote(children) => {
                    // `Inline::Footnote` renders as `" [" + children + "]"` (2-char prefix, 1-char suffix).
                    // If the plain edit stays strictly inside `[...]`, splice the footnote's children
                    // in place so typo fixes never demote the footnote into body text.
                    let inner_start = node_start + 2;
                    let inner_end = node_end.saturating_sub(1);
                    if node_end >= node_start + 3
                        && ctx.old_start >= inner_start
                        && ctx.old_end <= inner_end
                    {
                        let mut inner_pos = inner_start;
                        let mut next_children = walk(children, &mut inner_pos, ctx);
                        if !ctx.inserted && !ctx.replacement.is_empty() {
                            next_children.push(Inline::Text(ctx.replacement.to_string()));
                            ctx.inserted = true;
                        }
                        if !plain_text_of_inlines(&next_children).trim().is_empty() {
                            out.push(Inline::Footnote(next_children));
                        } else {
                            ctx.loss.lost_footnotes += 1;
                        }
                        *pos = node_end;
                    } else {
                        ctx.loss.lost_footnotes += 1;
                        let mut fn_plain = String::new();
                        Inline::Footnote(children).plain_text(&mut fn_plain);
                        let next = splice_str(&fn_plain, node_start, ctx);
                        if !next.is_empty() {
                            out.push(Inline::Text(next));
                        }
                        *pos = node_end;
                    }
                }
                Inline::LineBreak => {
                    ctx.loss.lost_formatting += 1;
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

    let mut loss = SpliceLoss::default();
    let mut current = std::mem::take(inlines);
    // Apply strictly separated hunks right-to-left so earlier offsets stay invariant.
    for hunk in hunks.iter().rev() {
        let mut ctx = SpliceCtx {
            old_start: hunk.old_start,
            old_end: hunk.old_end,
            replacement: &hunk.replacement,
            inserted: false,
            loss: &mut loss,
        };
        let mut pos = 0usize;
        let mut next = walk(current, &mut pos, &mut ctx);
        if !ctx.inserted && !hunk.replacement.is_empty() {
            next.push(Inline::Text(hunk.replacement.clone()));
        }
        current = normalize_inlines(next);
    }

    let mut warnings = Vec::new();
    if plain_text_of_inlines(&current) != new_text {
        *inlines = vec![Inline::Text(new_text.to_string())];
        warnings.push(
            "block structure could not be partially spliced; replaced block with plain text (use format='markup' for lossless inline edits)"
                .into(),
        );
    } else {
        *inlines = current;
        if loss.lost_ruby > 0 {
            warnings.push(format!(
                "edited span overlapped {} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved",
                loss.lost_ruby
            ));
        }
        if loss.lost_footnotes > 0 {
            warnings.push(format!(
                "edited span overlapped {} inline footnote(s) which were flattened to plain text",
                loss.lost_footnotes
            ));
        }
        if loss.lost_formatting > 0 {
            warnings.push(format!(
                "edited span crossed {} inline formatting span(s) (emphasis, strong, super/subscript, or line break); use format='markup' for lossless inline edits",
                loss.lost_formatting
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

#[cfg(test)]
mod tests {
    use super::replace::{
        find_match_char_ranges, replace_in_block, replace_in_string, sample_from_segments,
    };
    use super::smarten::{RuleMask, SmartPass};
    use super::*;
    use crate::model::LiteraryNode;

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
        let mut blk = Block::paragraph(vec![
            Inline::Text("White Pigskin.—".into()),
            Inline::Emphasis(vec![Inline::Text("Basle".into())]),
            Inline::Text(", 1512.".into()),
        ]);
        assert_eq!(blk.plain_text(), "White Pigskin.—Basle, 1512.");
        let n = replace_in_block(&mut blk, "—Basle, 1512", "—BASLE, 1512", &exact());
        assert_eq!(n, 1);
        assert_eq!(blk.plain_text(), "White Pigskin.—BASLE, 1512.");

        // Double-space spanning Text(" ") + LineBreak must match just like read_chapter shows.
        let mut lb_blk = Block::paragraph(vec![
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
                blocks: vec![Block::paragraph(vec![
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
        let Block::Paragraph {
            content: ref inlines,
            ..
        } = work.tree[0].blocks[0]
        else {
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
        let Block::Paragraph {
            content: ref inlines,
            ..
        } = work.tree[0].blocks[0]
        else {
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
        let Block::Paragraph {
            content: ref inlines,
            ..
        } = work.tree[0].blocks[0]
        else {
            panic!("expected paragraph");
        };
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
        )));
    }

    #[test]
    fn canonical_markup_round_trips_all_inline_variants_and_entities() {
        let rich = vec![
            Inline::Text("A & B < C > D ".into()),
            Inline::Strong(vec![
                Inline::Text("bold ".into()),
                Inline::Emphasis(vec![Inline::Text("and italic".into())]),
            ]),
            Inline::Text(" H".into()),
            Inline::Subscript("2".into()),
            Inline::Text("O".into()),
            Inline::Superscript("1".into()),
            Inline::LineBreak,
            Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            },
            Inline::Footnote(vec![
                Inline::Text("See ".into()),
                Inline::Emphasis(vec![Inline::Text("note".into())]),
                Inline::Text(" <3 & more".into()),
            ]),
        ];

        let serialized = format_inlines_markup(&rich);
        assert_eq!(
            serialized,
            "A &amp; B &lt; C > D <b>bold <i>and italic</i></b> H<sub>2</sub>O<sup>1</sup><br/><ruby>漢字<rt>かんじ</rt></ruby><fn>See <i>note</i> &lt;3 &amp; more</fn>"
        );
        let reparsed = parse_inlines_markup(&serialized).expect("round-trip parse");
        assert_eq!(reparsed, rich);
        assert_eq!(format_inlines_markup(&reparsed), serialized);

        // Input ergonomics: <br>, <br />, bare &, numeric/hex entities, multi-pair <ruby>.
        let ergonomic = parse_inlines_markup(
            "R&D &#65; &#x42; &quot;hi&apos;<br>line2<br /><ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>",
        )
        .expect("ergonomic parse");
        assert_eq!(
            ergonomic,
            vec![
                Inline::Text("R&D A B \"hi'".into()),
                Inline::LineBreak,
                Inline::Text("line2".into()),
                Inline::LineBreak,
                Inline::Ruby {
                    base: "漢".into(),
                    annotation: "かん".into(),
                },
                Inline::Ruby {
                    base: "字".into(),
                    annotation: "じ".into(),
                },
            ]
        );
    }

    #[test]
    fn canonical_markup_rejects_malformed_and_non_canonical_inputs() {
        let cases = [
            ("<strong>hi</strong>", "use canonical '<b>...</b>'"),
            ("<em>hi</em>", "use canonical '<i>...</i>'"),
            ("<b class=\"x\">hi</b>", "no attributes"),
            ("<b>unclosed", "unclosed '<b>'"),
            ("<b><i>bad</b></i>", "mismatched closing tag"),
            ("text</b>", "unexpected closing tag"),
            ("a</br>b", "self-closing"),
            ("<b/>", "only <br/>"),
            ("<fn>outer <fn>inner</fn></fn>", "nested <fn>"),
            ("<fn>   </fn>", "must not be empty"),
            ("<sup><i>nested</i></sup>", "cannot contain nested tags"),
            ("<sup></sup>", "must not be empty"),
            ("<sub><b>nested</b></sub>", "cannot contain nested tags"),
            ("<ruby></ruby>", "must contain base text"),
            ("<ruby>base</ruby>", "must be followed by <rt>"),
            ("<ruby><rt>rt</rt></ruby>", "must not be empty"),
            ("<ruby>base<rt></rt></ruby>", "must not be empty"),
            (
                "<ruby>base<rt><i>x</i></rt></ruby>",
                "cannot contain nested tags",
            ),
            ("<rt>orphan</rt>", "only allowed inside <ruby>"),
            ("a < b", "unescaped '<'"),
            ("a &nbsp; b", "unsupported entity"),
            ("a &#0; b", "invalid Unicode scalar value"),
            ("a &#xD800; b", "invalid Unicode scalar value"),
            ("a\0b", "NUL"),
        ];
        for (input, needle) in cases {
            let err = parse_inlines_markup(input)
                .expect_err(&format!("expected error for input: {input:?}"));
            assert!(
                err.contains(needle),
                "for {input:?}, expected error containing {needle:?}, got: {err}"
            );
        }

        // Excessive nesting depth (> 16).
        let deep = format!("{}x{}", "<b>".repeat(17), "</b>".repeat(17));
        assert!(parse_inlines_markup(&deep).unwrap_err().contains("depth"));
    }

    #[test]
    fn plain_edit_multi_hunk_preserves_intermediate_formatting_and_warns_on_straddle() {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![
                    Inline::Text("Start typo ".into()),
                    Inline::Emphasis(vec![Inline::Text("preserved italic".into())]),
                    Inline::Text(" and ".into()),
                    Inline::Strong(vec![Inline::Text("preserved bold".into())]),
                    Inline::Text(" end typo.".into()),
                ])],
                children: Vec::new(),
            }],
            ..Default::default()
        };

        // Two-point typo fix on opposite sides of Emphasis and Strong must preserve BOTH spans.
        let res = edit_block_text(
            &mut work,
            NodeId(1),
            0,
            "Start fixed preserved italic and preserved bold end fixed.".into(),
        )
        .unwrap();
        assert!(res.changed);
        assert!(
            res.warnings.is_empty(),
            "multi-hunk edit around untouched spans must not warn: {:?}",
            res.warnings
        );
        let Block::Paragraph {
            content: ref inlines,
            ..
        } = work.tree[0].blocks[0]
        else {
            panic!("expected paragraph");
        };
        assert_eq!(
            format_inlines_markup(inlines),
            "Start fixed <i>preserved italic</i> and <b>preserved bold</b> end fixed."
        );

        // Editing across an Emphasis boundary warns explicitly instead of silently flattening.
        let straddle = edit_block_text(
            &mut work,
            NodeId(1),
            0,
            "Completely rewritten text and preserved bold end fixed.".into(),
        )
        .unwrap();
        assert!(straddle.changed);
        assert!(
            straddle
                .warnings
                .iter()
                .any(|w| w.contains("inline formatting span") && w.contains("format='markup'")),
            "expected explicit formatting loss warning, got: {:?}",
            straddle.warnings
        );
        // Meanwhile the untouched Strong span further right still survived!
        let Block::Paragraph {
            content: ref inlines,
            ..
        } = work.tree[0].blocks[0]
        else {
            panic!("expected paragraph");
        };
        assert!(
            inlines.iter().any(
                |i| matches!(i, Inline::Strong(c) if plain_text_of_inlines(c) == "preserved bold")
            ),
            "untouched bold span should still survive: {inlines:?}"
        );
    }

    #[test]
    fn edit_block_text_with_markup_and_alignment_handles_noops_and_errors() {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![
                    Block::paragraph(vec![
                        Inline::Text("Hello ".into()),
                        Inline::Emphasis(vec![Inline::Text("world".into())]),
                    ]),
                    Block::Image {
                        asset_id: AssetId("img1".into()),
                        alt: "alt".into(),
                        caption: Some("Fig. 1".into()),
                    },
                ],
                children: Vec::new(),
            }],
            ..Default::default()
        };

        // Markup no-op returns changed = false.
        let noop = edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            Some("Hello <i>world</i>".into()),
            TextFormat::Markup,
            None,
        )
        .unwrap();
        assert!(!noop.changed);

        // Invalid markup fails without mutating existing content or alignment.
        let bad = edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            Some("Hello <b>unclosed".into()),
            TextFormat::Markup,
            Some(BlockAlignPatch::Center),
        );
        assert!(bad.is_err());
        assert_eq!(work.tree[0].blocks[0].align(), None);

        // Atomic markup + alignment update succeeds.
        let ok = edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            Some("Hello <b>brave</b> <i>world</i>".into()),
            TextFormat::Markup,
            Some(BlockAlignPatch::Center),
        )
        .unwrap();
        assert!(ok.changed);
        assert_eq!(work.tree[0].blocks[0].align(), Some(TextAlign::Center));

        // Alignment-only reset to Inherit works without touching text.
        let reset = edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            None,
            TextFormat::Plain,
            Some(BlockAlignPatch::Inherit),
        )
        .unwrap();
        assert!(reset.changed);
        assert_eq!(work.tree[0].blocks[0].align(), None);
        assert_eq!(work.tree[0].blocks[0].plain_text(), "Hello brave world");

        // Image block rejects align and markup format.
        assert!(
            edit_block_text_with(
                &mut work,
                NodeId(1),
                1,
                None,
                TextFormat::Plain,
                Some(BlockAlignPatch::Center),
            )
            .is_err()
        );
        assert!(
            edit_block_text_with(
                &mut work,
                NodeId(1),
                1,
                Some("<b>Fig. 1</b>".into()),
                TextFormat::Markup,
                None,
            )
            .is_err()
        );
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

    /// Prose covering every rule interaction, including touching quotes (`"'`, `'"`, `'''`, `""`),
    /// nested quotes (`"'hello'"`, `'"hello"'`, `'''hello'''`), and quotes touching URLs across
    /// languages: every way of splitting the rules into passes must land on the all-rules result.
    const PROSE: &[(Option<&str>, &str)] = &[
        (None, "An Ordinary Person“s Daily Life -- \"hello\"..."),
        (None, "An Ordinary Person\"s Daily Life -- Person''s"),
        (
            None,
            "Cut 12\" x 5' 6\" board -- '90s rock 'n' roll, 'tis 'em",
        ),
        (None, "''But wait,'' he said..."),
        (
            None,
            "In \"1999\" we cut 12\" boards; he is 5'11\" and ran 1'30\".",
        ),
        (None, "\"He is 5'11\"\" and 5''' and 12\"' and 5'\"hello\""),
        (None, "She said -- \"it's 'fine' ...\"  really,   truly."),
        (None, "See https://example.com/a--b/it's...ok -- \"nice\"."),
        (None, "She got all \"A\"s and Person\"s book arrived."),
        (Some("de"), "Sie bekam nur \"A\"s und Person\"s Buch."),
        (None, "\"'hello'\""),
        (None, "'\"hello\"'"),
        (None, "'''hello'''"),
        (None, "\"hello'\""),
        (None, "'hello\"'"),
        (None, "'''"),
        (None, "\"\""),
        (None, "\"'"),
        (None, "'\""),
        (None, "'''''"),
        (None, "\"'90s\" and '\"hello --\"' and '\"...\"'"),
        (None, "\"https://example.com\""),
        (None, "'https://example.com'"),
        (None, "\"'https://example.com'\""),
        (None, "'\"https://example.com\"'"),
        (None, "'''https://example.com'''"),
        (None, "See \"https://example.com/a--b/it's...ok\"."),
        (None, "See 'https://example.com/a--b/it's...ok'."),
        (None, "https://example.com\" said"),
        (
            None,
            "https://example.com/2024\" and \"https://example.com/\"",
        ),
        (None, "See https://example.com...\"hello\"."),
        (
            Some("en"),
            "\"'hello'\" '\"hello\"' '''hello''' \"https://example.com\"",
        ),
        (Some("de"), "Er sagte \"Hallo\" -- und 'ja' ... 5' 6\""),
        (
            Some("de"),
            "\"'Hallo'\" '\"Hallo\"' '''Hallo''' \"https://example.com\"",
        ),
        (Some("fr"), "Il a dit \"bonjour\"... -- c'est 'bien'"),
        (
            Some("fr"),
            "\"'bonjour'\" '\"bonjour\"' '''bonjour''' \"https://example.com\"",
        ),
        (Some("pl"), "Powiedział \"cześć\" -- 'twixt..."),
        (
            Some("pl"),
            "\"'cześć'\" '\"cześć\"' '''cześć''' \"https://example.com\"",
        ),
        (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\" -- 12\""),
        (
            Some("he"),
            "\"'שלום'\" '\"שלום\"' ר'\" ר\"' \"'ר'\" \"https://example.com\"",
        ),
        (Some("ja"), "「'き'」、'x' ... --"),
        (
            Some("ja"),
            "\"'き'\" '\"き\"' '''き''' \"https://example.com\"",
        ),
    ];

    #[test]
    fn smarten_handles_touching_quotes_and_quotes_touching_urls() {
        assert_eq!(smarten_text("\"'hello'\""), "“‘hello’”");
        assert_eq!(smarten_text("'\"hello\"'"), "‘“hello”’");
        assert_eq!(smarten_text("'''hello'''"), "“‘hello”’");
        assert_eq!(smarten_text("\"hello'\""), "“hello’”");
        assert_eq!(smarten_text("'hello\"'"), "‘hello”’");
        assert_eq!(smarten_text("'''"), "“‘");
        assert_eq!(smarten_text("\"\""), "“”");
        assert_eq!(smarten_text("\"'"), "“‘");
        assert_eq!(smarten_text("'\""), "‘”");
        assert_eq!(smarten_text("\"'90s\""), "“’90s”");
        assert_eq!(smarten_text("'\"hello --\"'"), "‘“hello —”’");
        assert_eq!(
            smarten_text("\"https://example.com\""),
            "“https://example.com”"
        );
        assert_eq!(
            smarten_text("'https://example.com'"),
            "‘https://example.com’"
        );
        assert_eq!(
            smarten_text("See \"https://example.com/a--b/it's...ok\"."),
            "See “https://example.com/a--b/it's...ok”."
        );
        assert_eq!(
            smarten_text("https://example.com\" said"),
            "https://example.com” said"
        );
        assert_eq!(
            smarten_text("\"https://example.com/\""),
            "“https://example.com/”"
        );
        assert_eq!(
            smarten_text_for_lang("'\"Hallo\"'", Some("de")),
            "‘„Hallo“’"
        );
        assert_eq!(
            smarten_text_for_lang("\"'bonjour'\" \"https://example.com\"", Some("fr")),
            "«‘bonjour’» «https://example.com»"
        );
        assert_eq!(smarten_text("She got all \"A\"s"), "She got all “A”s");
        assert_eq!(
            smarten_text("Person\"s hat and Person“s coat"),
            "Person’s hat and Person’s coat"
        );
        assert_eq!(
            smarten_text_for_lang("Sie bekam nur \"A\"s", Some("de")),
            "Sie bekam nur „A“s"
        );
        assert_eq!(
            smarten_text_for_lang("\"'cześć'\"", Some("pl")),
            "„‘cześć’”"
        );
    }

    #[test]
    fn smart_rule_subsets_commute_on_combinatorial_touching_patterns() {
        let all = SmartRule::ALL;
        let tokens = [
            "\"",
            "'",
            "''",
            "'''",
            "“",
            "”",
            "‘",
            "’",
            "«",
            "»",
            "„",
            "--",
            "...",
            " ",
            "  ",
            "a",
            "s",
            "n'",
            "5",
            "5'",
            "11\"",
            "90s",
            "ר",
            "ה",
            "https://x.co",
            "https://x.co/",
            "https://x.co/1",
            "www.x.co",
            ".",
            ")",
        ];
        // Deterministic PRNG over 3- to 5-token concatenations to catch cross-rule edge cases.
        let mut seed: u64 = 0x5EED_CAFE_1234_5678;
        let mut next_u64 = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            seed
        };
        let langs = [None, Some("de"), Some("fr"), Some("pl"), Some("he")];
        let mut samples = Vec::with_capacity(600);
        for _ in 0..400 {
            let count = 3 + (next_u64() as usize % 3);
            let mut s = String::new();
            for _ in 0..count {
                s.push_str(tokens[next_u64() as usize % tokens.len()]);
            }
            samples.push(s);
        }
        // Plus all 2-token pairs of the most quote-dense tokens.
        let dense = [
            "\"",
            "'",
            "''",
            "'''",
            "“",
            "”",
            "5",
            "a",
            "s",
            "ר",
            "https://x.co",
            "--",
            "...",
        ];
        for &a in &dense {
            for &b in &dense {
                samples.push(format!("{a}{b}"));
            }
        }
        for lang in langs {
            for sample in &samples {
                let full = smarten_text_for_lang(sample, lang);
                assert_eq!(
                    smarten_text_for_lang(&full, lang),
                    full,
                    "not idempotent for lang={lang:?} sample={sample:?} -> {full:?}"
                );
                // Check single-rule chains (forward & reverse) and complement 2-pass splits.
                for order in [all.to_vec(), all.iter().rev().copied().collect()] {
                    let mut text = sample.clone();
                    for rule in order {
                        let once = smarten_with(&text, lang, &[rule]);
                        assert_eq!(
                            smarten_with(&once, lang, &[rule]),
                            once,
                            "{rule:?} not idempotent on {sample:?} ({lang:?}) -> {once:?}"
                        );
                        text = once;
                    }
                    assert_eq!(text, full, "rule-by-rule != full on {sample:?} ({lang:?})");
                }
                for mask in [
                    SmartRule::DoubleQuotes.bit(),
                    SmartRule::SingleQuotes.bit(),
                    SmartRule::Primes.bit(),
                    SmartRule::Hebrew.bit(),
                    SmartRule::DoubleQuotes.bit() | SmartRule::SingleQuotes.bit(),
                ] {
                    let a: Vec<SmartRule> =
                        all.into_iter().filter(|r| mask & r.bit() != 0).collect();
                    let b: Vec<SmartRule> =
                        all.into_iter().filter(|r| mask & r.bit() == 0).collect();
                    let ab = smarten_with(&smarten_with(sample, lang, &a), lang, &b);
                    let ba = smarten_with(&smarten_with(sample, lang, &b), lang, &a);
                    assert_eq!(
                        ab, full,
                        "{a:?} then {b:?} != full on {sample:?} ({lang:?})"
                    );
                    assert_eq!(
                        ba, full,
                        "{b:?} then {a:?} != full on {sample:?} ({lang:?})"
                    );
                }
            }
        }
    }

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

    #[test]
    fn smart_typography_curls_quotes_across_inline_span_boundaries() {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(
                    parse_inlines_markup(
                        r#"He said "<i>hello</i>" and '<i>bye</i>'. "<b>Bold</b> world""#,
                    )
                    .unwrap(),
                )],
                children: vec![],
            }],
            ..Work::default()
        };
        let res =
            apply_smart_typography(&mut work, None, false, &SmartTypographyOptions::default())
                .unwrap();
        assert_eq!(res.substitutions, 6);
        let Block::Paragraph { ref content, .. } = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            format_inlines_markup(content),
            "He said “<i>hello</i>” and ‘<i>bye</i>’. “<b>Bold</b> world”"
        );
    }

    #[test]
    fn find_and_replace_does_not_bridge_embedded_footnotes_and_markup_entities_scale() {
        // 1. Find & Replace must never match prose bridged across an embedded footnote.
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(
                    parse_inlines_markup("Alpha<fn>note</fn> beta.").unwrap(),
                )],
                children: vec![],
            }],
            ..Work::default()
        };
        let res = replace_text(&mut work, None, "Alpha beta", "REPL", &exact(), false).unwrap();
        assert_eq!(res.replacements, 0);

        // 2. Entity parser handles >16-byte entity candidates consistently.
        assert!(parse_inlines_markup("&#9999999999999999;").is_err());
        assert!(parse_inlines_markup("&verylongunsupportedentityname;").is_err());
        let decoded = parse_inlines_markup("&#x00000000000000041;").unwrap();
        assert_eq!(format_inlines_markup(&decoded), "A");
        let bare = parse_inlines_markup("A & B; stays literal").unwrap();
        assert_eq!(format_inlines_markup(&bare), "A &amp; B; stays literal");
    }

    #[test]
    fn qa_regressions_markup_normalization_splicer_smarten_and_read_chapter_markup() {
        // 1. Nested same-kind emphasis/strong collapses, adjacent identical spans merge, and <BR/> gives canonical hint.
        let nested_em = parse_inlines_markup("<i><i>nested</i></i>").unwrap();
        assert_eq!(
            nested_em,
            vec![Inline::Emphasis(vec![Inline::Text("nested".into())])]
        );
        assert_eq!(format_inlines_markup(&nested_em), "<i>nested</i>");

        let nested_strong = parse_inlines_markup("<b><b>bold</b></b><b> tail</b>").unwrap();
        assert_eq!(
            nested_strong,
            vec![Inline::Strong(vec![Inline::Text("bold tail".into())])]
        );
        assert_eq!(format_inlines_markup(&nested_strong), "<b>bold tail</b>");

        let adj_em = parse_inlines_markup("<i>a</i><i>b</i>").unwrap();
        assert_eq!(format_inlines_markup(&adj_em), "<i>ab</i>");

        let br_err = parse_inlines_markup("line1<BR/>line2").unwrap_err();
        assert!(
            br_err.contains("use canonical '<br/>'"),
            "expected canonical <br/> hint, got: {br_err}"
        );

        // 2. Symmetric 512 KiB size cap applies to plain edits and image caption edits.
        let mut cap_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Cap".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("short".into())]),
                    Block::Image {
                        asset_id: AssetId("img1".into()),
                        alt: "alt".into(),
                        caption: Some("cap".into()),
                    },
                ],
                children: vec![],
            }],
            ..Work::default()
        };
        let huge = "a".repeat(512 * 1024 + 1);
        assert!(edit_block_text(&mut cap_work, NodeId(1), 0, huge.clone()).is_err());
        assert!(edit_block_text(&mut cap_work, NodeId(1), 1, huge).is_err());

        // 3. Plain edit inside footnote brackets preserves Inline::Footnote, and word-extending suffix
        //    at trailing edge of <b>/<i> stays styled while trailing punctuation stays outside.
        let mut splice_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Splice".into(),
                blocks: vec![
                    Block::paragraph(parse_inlines_markup("three<fn>note A</fn> four").unwrap()),
                    Block::paragraph(
                        parse_inlines_markup("three<fn>see <b>bold</b></fn> four").unwrap(),
                    ),
                    Block::paragraph(parse_inlines_markup("The <b>quick</b> fox").unwrap()),
                ],
                children: vec![],
            }],
            ..Work::default()
        };
        assert_eq!(
            splice_work.tree[0].blocks[0].plain_text(),
            "three [note A] four"
        );
        let fn_edit = edit_block_text(
            &mut splice_work,
            NodeId(1),
            0,
            "three [note AA] four".into(),
        )
        .unwrap();
        assert!(fn_edit.changed);
        assert!(
            fn_edit.warnings.is_empty(),
            "in-place footnote edit must not warn: {:?}",
            fn_edit.warnings
        );
        let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), "three<fn>note AA</fn> four");

        let styled_fn = edit_block_text(
            &mut splice_work,
            NodeId(1),
            1,
            "three [see bolder] four".into(),
        )
        .unwrap();
        assert!(styled_fn.changed);
        assert!(styled_fn.warnings.is_empty());
        let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            format_inlines_markup(content),
            "three<fn>see <b>bolder</b></fn> four"
        );

        let word_ext =
            edit_block_text(&mut splice_work, NodeId(1), 2, "The quickly fox".into()).unwrap();
        assert!(word_ext.changed);
        assert!(word_ext.warnings.is_empty());
        let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[2] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), "The <b>quickly</b> fox");

        let punct =
            edit_block_text(&mut splice_work, NodeId(1), 2, "The quickly! fox".into()).unwrap();
        assert!(punct.changed);
        let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[2] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), "The <b>quickly</b>! fox");

        // Word-extending insertion followed by a space keeps the trailing space outside `<b>`.
        let mut glued_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Glued".into(),
                blocks: vec![Block::paragraph(
                    parse_inlines_markup("<b>quick</b>fox").unwrap(),
                )],
                children: vec![],
            }],
            ..Work::default()
        };
        let split_res =
            edit_block_text(&mut glued_work, NodeId(1), 0, "quickly fox".into()).unwrap();
        assert!(split_res.changed);
        assert!(split_res.warnings.is_empty());
        let Block::Paragraph { ref content, .. } = glued_work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), "<b>quickly</b> fox");

        // 4. Smart Typography after a footnote opens quotes cleanly instead of closing them.
        let mut smart_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Smart".into(),
                blocks: vec![Block::paragraph(
                    parse_inlines_markup(r#""B"<fn>"C"</fn>"D""#).unwrap(),
                )],
                children: vec![],
            }],
            ..Work::default()
        };
        let smart_res = apply_smart_typography(
            &mut smart_work,
            None,
            false,
            &SmartTypographyOptions::default(),
        )
        .unwrap();
        assert_eq!(smart_res.substitutions, 6);
        let Block::Paragraph { ref content, .. } = smart_work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), "“B”<fn>“C”</fn>“D”");

        // 5. read_chapter(format=Markup, include_inlines=false) populates blockquote children + list/table markup.
        let read_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Markup Read".into(),
                blocks: vec![
                    Block::BlockQuote(vec![Block::aligned_paragraph(
                        parse_inlines_markup("<i>Epigraph</i>").unwrap(),
                        Some(TextAlign::Right),
                    )]),
                    Block::List {
                        ordered: false,
                        items: vec![parse_inlines_markup("Item <b>one</b>").unwrap()],
                    },
                    Block::Table {
                        headers: vec![parse_inlines_markup("<i>Head</i>").unwrap()],
                        rows: vec![vec![parse_inlines_markup("<b>Cell</b>").unwrap()]],
                    },
                ],
                children: vec![],
            }],
            ..Work::default()
        };
        let view = read_chapter_with(
            &read_work,
            &BTreeMap::new(),
            NodeId(1),
            0,
            20,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_inlines: false,
            },
        )
        .unwrap();
        let q_children = view.blocks[0]
            .children
            .as_ref()
            .expect("blockquote children in markup mode");
        assert_eq!(q_children[0].markup.as_deref(), Some("<i>Epigraph</i>"));
        assert_eq!(q_children[0].align, Some(TextAlign::Right));
        assert!(q_children[0].inlines.is_none());
        assert_eq!(
            view.blocks[1].list_items_markup.as_deref(),
            Some(&["Item <b>one</b>".to_string()][..])
        );
        assert_eq!(
            view.blocks[2].table_headers_markup.as_deref(),
            Some(&["<i>Head</i>".to_string()][..])
        );
        assert_eq!(
            view.blocks[2].table_rows_markup.as_deref(),
            Some(&[vec!["<b>Cell</b>".to_string()]][..])
        );
    }
}
