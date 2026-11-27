use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work, primary_lang_subtag};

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
    pub replacements: usize,
    pub affected_nodes: Vec<NodeId>,
    pub samples: Vec<TypographyDiffSample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypographyDiffSample {
    pub node_id: NodeId,
    /// `None` means the node's title; `Some(idx)` means block index `idx`.
    pub block_index: Option<usize>,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypographyCleanReport {
    pub dry_run: bool,
    pub blocks_modified: usize,
    pub titles_modified: usize,
    pub samples: Vec<TypographyDiffSample>,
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
        .map(|(i, b)| ReadableBlock {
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

/// Deterministic find-and-replace across either specified nodes (containers automatically expanded)
/// or the entire work, with full `dry_run` preview support and before/after diff samples.
pub fn replace_text(
    work: &mut Work,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    case_sensitive: bool,
    dry_run: bool,
    include_titles: bool,
) -> Result<ReplaceReport, String> {
    const MAX_SAMPLES: usize = 20;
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
        samples: Vec::new(),
    };

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        dry_run: bool,
        include_titles: bool,
        report: &mut ReplaceReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let mut count = 0usize;
                if include_titles {
                    let before_t = node.title.clone();
                    let mut candidate_t = before_t.clone();
                    let tc = replace_in_string(&mut candidate_t, find, replace, case_sensitive);
                    if tc > 0 {
                        if report.samples.len() < MAX_SAMPLES {
                            let (b, a) = excerpt_diff_pair(&before_t, &candidate_t, 140);
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: None,
                                before: b,
                                after: a,
                            });
                        }
                        if !dry_run {
                            node.title = candidate_t;
                        }
                        count += tc;
                    }
                }
                for (bidx, block) in node.blocks.iter_mut().enumerate() {
                    let before_text = block.plain_text();
                    let bc = if dry_run {
                        let mut clone = block.clone();
                        let c = replace_in_block(&mut clone, find, replace, case_sensitive);
                        if c > 0 && report.samples.len() < MAX_SAMPLES {
                            let (b, a) = excerpt_diff_pair(&before_text, &clone.plain_text(), 140);
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: b,
                                after: a,
                            });
                        }
                        c
                    } else {
                        let c = replace_in_block(block, find, replace, case_sensitive);
                        if c > 0 && report.samples.len() < MAX_SAMPLES {
                            let (b, a) = excerpt_diff_pair(&before_text, &block.plain_text(), 140);
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: b,
                                after: a,
                            });
                        }
                        c
                    };
                    count += bc;
                }
                if count > 0 {
                    report.replacements += count;
                    report.affected_nodes.push(node.id);
                }
            }
            walk(
                &mut node.children,
                scope,
                find,
                replace,
                case_sensitive,
                dry_run,
                include_titles,
                report,
            );
        }
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        find,
        replace,
        case_sensitive,
        dry_run,
        include_titles,
        &mut report,
    );

    Ok(report)
}

/// Applies (or previews when `dry_run = true`) craft bookbinding smart typography cleanup.
/// Expands container IDs in `scope` and guarantees strict idempotency.
pub fn apply_smart_typography(
    work: &mut Work,
    scope: Option<&[NodeId]>,
    dry_run: bool,
) -> Result<TypographyCleanReport, String> {
    const MAX_SAMPLES: usize = 20;
    let expanded_scope: Option<HashSet<NodeId>> = match scope {
        Some(ids) => Some(work.expand_node_ids(ids)?.into_iter().collect()),
        None => None,
    };

    let mut report = TypographyCleanReport {
        dry_run,
        blocks_modified: 0,
        titles_modified: 0,
        samples: Vec::new(),
    };

    let lang = work.effective_language().map(str::to_string);

    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        lang: Option<&str>,
        dry_run: bool,
        report: &mut TypographyCleanReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let cleaned_title = smarten_text_for_lang(&node.title, lang);
                if cleaned_title != node.title {
                    if report.samples.len() < MAX_SAMPLES {
                        let (b, a) = excerpt_diff_pair(&node.title, &cleaned_title, 140);
                        report.samples.push(TypographyDiffSample {
                            node_id: node.id,
                            block_index: None,
                            before: b,
                            after: a,
                        });
                    }
                    if !dry_run {
                        node.title = cleaned_title;
                    }
                    report.titles_modified += 1;
                }
                for (bidx, block) in node.blocks.iter_mut().enumerate() {
                    let before_text = block.plain_text();
                    let changed = if dry_run {
                        let mut clone = block.clone();
                        let ch = smarten_block(&mut clone, lang);
                        if ch && report.samples.len() < MAX_SAMPLES {
                            let (b, a) = excerpt_diff_pair(&before_text, &clone.plain_text(), 140);
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: b,
                                after: a,
                            });
                        }
                        ch
                    } else {
                        let ch = smarten_block(block, lang);
                        if ch && report.samples.len() < MAX_SAMPLES {
                            let (b, a) = excerpt_diff_pair(&before_text, &block.plain_text(), 140);
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: b,
                                after: a,
                            });
                        }
                        ch
                    };
                    if changed {
                        report.blocks_modified += 1;
                    }
                }
            }
            walk(&mut node.children, scope, lang, dry_run, report);
        }
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        lang.as_deref(),
        dry_run,
        &mut report,
    );
    Ok(report)
}

/// Produces a focused window around the first differing character so late-paragraph
/// changes are immediately visible in dry-run samples.
fn excerpt_diff_pair(before: &str, after: &str, max_chars: usize) -> (String, String) {
    let b_chars: Vec<char> = before.chars().collect();
    let a_chars: Vec<char> = after.chars().collect();
    if b_chars.len() <= max_chars && a_chars.len() <= max_chars {
        return (before.to_string(), after.to_string());
    }
    let diff_pos = b_chars
        .iter()
        .zip(a_chars.iter())
        .position(|(x, y)| x != y)
        .unwrap_or_else(|| b_chars.len().min(a_chars.len()));
    let lead_context = max_chars / 3;
    let start = diff_pos.saturating_sub(lead_context);

    let slice_window = |chars: &[char]| -> String {
        let end = (start + max_chars).min(chars.len());
        let mut s = String::new();
        if start > 0 {
            s.push('…');
        }
        s.extend(&chars[start.min(chars.len())..end]);
        if end < chars.len() {
            s.push('…');
        }
        s
    };
    (slice_window(&b_chars), slice_window(&a_chars))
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

fn replace_in_block(block: &mut Block, find: &str, replace: &str, case_sensitive: bool) -> usize {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => replace_in_inlines(inlines, find, replace, case_sensitive),
        Block::BlockQuote(blocks) => blocks
            .iter_mut()
            .map(|b| replace_in_block(b, find, replace, case_sensitive))
            .sum(),
        Block::List { items, .. } => items
            .iter_mut()
            .map(|item| replace_in_inlines(item, find, replace, case_sensitive))
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                total += replace_in_inlines(cell, find, replace, case_sensitive);
            }
            for row in rows {
                for cell in row {
                    total += replace_in_inlines(cell, find, replace, case_sensitive);
                }
            }
            total
        }
        Block::Image {
            caption: Some(c), ..
        } => replace_in_string(c, find, replace, case_sensitive),
        _ => 0,
    }
}

/// Replaces matches across an inline sequence—including phrases that cross `Emphasis`/`Strong`
/// boundaries or `LineBreak`s—so `replace_text` matches the exact visible text shown by `read_chapter`.
fn replace_in_inlines(
    inlines: &mut Vec<Inline>,
    find: &str,
    replace: &str,
    case_sensitive: bool,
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
        case_sensitive: bool,
        hits: &mut usize,
    ) {
        for i in inlines {
            match i {
                Inline::Footnote(children) => {
                    *hits += replace_in_inlines(children, find, replace, case_sensitive);
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    replace_footnotes(children, find, replace, case_sensitive, hits);
                }
                _ => {}
            }
        }
    }
    replace_footnotes(inlines, find, replace, case_sensitive, &mut footnote_hits);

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
    let ranges = find_match_char_ranges(&flat, find, case_sensitive);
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
/// length-changing case folds safely without ever slicing mid-character.
fn find_match_char_ranges(s: &str, find: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if find.is_empty() || s.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        let mut byte_to_char: Vec<(usize, usize)> = Vec::new();
        for (ci, (bi, _)) in s.char_indices().enumerate() {
            byte_to_char.push((bi, ci));
        }
        let total_chars = byte_to_char.len();
        let to_char_idx = |byte_pos: usize| -> usize {
            if byte_pos >= s.len() {
                total_chars
            } else {
                byte_to_char
                    .binary_search_by_key(&byte_pos, |&(b, _)| b)
                    .map(|idx| byte_to_char[idx].1)
                    .unwrap_or(total_chars)
            }
        };
        let mut ranges = Vec::new();
        let mut search_from = 0usize;
        while let Some(rel) = s[search_from..].find(find) {
            let bs = search_from + rel;
            let be = bs + find.len();
            ranges.push((to_char_idx(bs), to_char_idx(be)));
            search_from = be;
        }
        return ranges;
    }

    let needle_chars: Vec<char> = find.to_lowercase().chars().collect();
    if needle_chars.is_empty() {
        return Vec::new();
    }
    let mut folded: Vec<char> = Vec::with_capacity(s.len());
    let mut orig_char_idx: Vec<usize> = Vec::with_capacity(s.len());
    let mut is_char_start: Vec<bool> = Vec::with_capacity(s.len());
    let mut is_char_end: Vec<bool> = Vec::with_capacity(s.len());

    for (ci, ch) in s.chars().enumerate() {
        let lower: Vec<char> = ch.to_lowercase().collect();
        let last_idx = lower.len().saturating_sub(1);
        for (k, lc) in lower.into_iter().enumerate() {
            folded.push(lc);
            orig_char_idx.push(ci);
            is_char_start.push(k == 0);
            is_char_end.push(k == last_idx);
        }
    }

    let nlen = needle_chars.len();
    if folded.len() < nlen {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut fi = 0usize;
    while fi + nlen <= folded.len() {
        if is_char_start[fi]
            && is_char_end[fi + nlen - 1]
            && folded[fi..fi + nlen] == needle_chars[..]
        {
            ranges.push((orig_char_idx[fi], orig_char_idx[fi + nlen - 1] + 1));
            fi += nlen;
        } else {
            fi += 1;
        }
    }
    ranges
}

fn replace_in_string(s: &mut String, find: &str, replace: &str, case_sensitive: bool) -> usize {
    if case_sensitive {
        let count = s.matches(find).count();
        if count > 0 {
            *s = s.replace(find, replace);
        }
        count
    } else {
        let needle_chars: Vec<char> = find.to_lowercase().chars().collect();
        if needle_chars.is_empty() {
            return 0;
        }
        let mut folded: Vec<char> = Vec::with_capacity(s.len());
        let mut orig_start: Vec<usize> = Vec::with_capacity(s.len());
        let mut orig_end: Vec<usize> = Vec::with_capacity(s.len());
        let mut is_char_start: Vec<bool> = Vec::with_capacity(s.len());
        let mut is_char_end: Vec<bool> = Vec::with_capacity(s.len());

        for (byte_idx, ch) in s.char_indices() {
            let ch_end = byte_idx + ch.len_utf8();
            let lower: Vec<char> = ch.to_lowercase().collect();
            let last_idx = lower.len().saturating_sub(1);
            for (k, lc) in lower.into_iter().enumerate() {
                folded.push(lc);
                orig_start.push(byte_idx);
                orig_end.push(ch_end);
                is_char_start.push(k == 0);
                is_char_end.push(k == last_idx);
            }
        }

        let nlen = needle_chars.len();
        if folded.len() < nlen {
            return 0;
        }

        let mut out = String::with_capacity(s.len());
        let mut copy_from = 0usize;
        let mut fi = 0usize;
        let mut count = 0usize;

        while fi + nlen <= folded.len() {
            if is_char_start[fi]
                && is_char_end[fi + nlen - 1]
                && folded[fi..fi + nlen] == needle_chars[..]
            {
                let match_start = orig_start[fi];
                let match_end = orig_end[fi + nlen - 1];
                if match_start >= copy_from {
                    out.push_str(&s[copy_from..match_start]);
                    out.push_str(replace);
                    copy_from = match_end;
                    count += 1;
                    fi += nlen;
                    continue;
                }
            }
            fi += 1;
        }

        if count > 0 {
            out.push_str(&s[copy_from..]);
            *s = out;
        }
        count
    }
}

fn smarten_block(block: &mut Block, lang: Option<&str>) -> bool {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => {
            let mut changed = false;
            for i in inlines {
                changed |= smarten_inline(i, lang);
            }
            changed
        }
        Block::BlockQuote(blocks) => {
            let mut changed = false;
            for b in blocks {
                changed |= smarten_block(b, lang);
            }
            changed
        }
        Block::List { items, .. } => {
            let mut changed = false;
            for item in items {
                for i in item {
                    changed |= smarten_inline(i, lang);
                }
            }
            changed
        }
        Block::Table { headers, rows } => {
            let mut changed = false;
            for cell in headers {
                for i in cell {
                    changed |= smarten_inline(i, lang);
                }
            }
            for row in rows {
                for cell in row {
                    for i in cell {
                        changed |= smarten_inline(i, lang);
                    }
                }
            }
            changed
        }
        Block::Image {
            caption: Some(c), ..
        } => {
            let next = smarten_text_for_lang(c, lang);
            if next != *c {
                *c = next;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn smarten_inline(inline: &mut Inline, lang: Option<&str>) -> bool {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
            let next = smarten_text_for_lang(s, lang);
            if next != *s {
                *s = next;
                true
            } else {
                false
            }
        }
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            let mut changed = false;
            for c in children {
                changed |= smarten_inline(c, lang);
            }
            changed
        }
        Inline::Ruby { .. } | Inline::LineBreak => false,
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

/// Replaces ONLY exact 3-dot runs (`...`) with `…`, leaving 4+ dot decorative separators
/// (such as 6–8 dot Arabic poetry dividers) untouched instead of turning them into mixed `……..`.
fn replace_exact_triple_dots(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut dots = 0usize;
    for ch in input.chars() {
        if ch == '.' {
            dots += 1;
        } else {
            if dots == 3 {
                out.push('…');
            } else {
                for _ in 0..dots {
                    out.push('.');
                }
            }
            dots = 0;
            out.push(ch);
        }
    }
    if dots == 3 {
        out.push('…');
    } else {
        for _ in 0..dots {
            out.push('.');
        }
    }
    out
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
    // Split out URL spans (`http://...`, `https://...`, `www....`) so dashes, ellipses,
    // and apostrophes inside links are never corrupted.
    let (open_dq, close_dq) = quote_pair_for_lang(lang);
    let mut result = String::with_capacity(input.len() + 8);
    let mut double_quote_open = false;
    let mut single_quote_open = false;
    let mut pos = 0usize;
    while pos < input.len() {
        if let Some((url_start, url_end)) = find_next_url_span(input, pos) {
            if url_start > pos {
                smarten_prose_segment(
                    &input[pos..url_start],
                    open_dq,
                    close_dq,
                    &mut result,
                    &mut double_quote_open,
                    &mut single_quote_open,
                );
            }
            result.push_str(&input[url_start..url_end]);
            pos = url_end;
        } else {
            smarten_prose_segment(
                &input[pos..],
                open_dq,
                close_dq,
                &mut result,
                &mut double_quote_open,
                &mut single_quote_open,
            );
            break;
        }
    }
    result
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

fn smarten_prose_segment(
    input: &str,
    open_dq: char,
    close_dq: char,
    out: &mut String,
    double_quote_open: &mut bool,
    single_quote_open: &mut bool,
) {
    let dotted = replace_exact_triple_dots(input);
    let s = dotted
        .replace("---", "—")
        .replace("--", "—")
        .replace("''", "\"");

    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();

        match ch {
            // Fix stray curly quote trapped inside an English contraction (e.g. `Person“s` -> `Person’s`),
            // ONLY when the trailing word is a real contraction suffix (`s`, `t`, `d`, `m`, `re`, `ve`, `ll`),
            // so malformed titles like `Mysterious”Philosopher”` stay idempotent instead of degrading.
            '“' | '”'
                if prev.is_some_and(|c| c.is_ascii_alphabetic())
                    && is_contraction_suffix(&chars[i + 1..]) =>
            {
                out.push('’');
            }
            '“' => {
                *double_quote_open = close_dq != '“';
                out.push('“');
            }
            '”' => {
                *double_quote_open = false;
                out.push('”');
            }
            '«' | '„' => {
                *double_quote_open = true;
                out.push(ch);
            }
            '»' => {
                *double_quote_open = false;
                out.push(ch);
            }
            '‘' => {
                *single_quote_open = true;
                out.push('‘');
            }
            '’' => {
                *single_quote_open = false;
                out.push('’');
            }
            '"' => {
                if prev.is_some_and(is_hebrew_letter) && next.is_some_and(is_hebrew_letter) {
                    // Hebrew acronym gershayim (e.g. צה"ל -> צה״ל).
                    out.push('\u{05F4}');
                } else if !*double_quote_open
                    && is_measurement_base(prev)
                    && !next.is_some_and(char::is_alphanumeric)
                {
                    out.push('″');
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
                                || matches!(p, '(' | '[' | '{' | '—' | '–' | '‘' | ':' | '=' | '/')
                                || (!p.is_alphanumeric()
                                    && !matches!(
                                        p,
                                        '.' | ',' | ';' | '!' | '?' | ')' | ']' | '}' | '’' | '”'
                                    ))
                        });
                    *double_quote_open = open;
                    out.push(if open { open_dq } else { close_dq });
                }
            }
            '\'' => {
                let is_compound_measurement = is_measurement_base(prev)
                    && next.is_some_and(|n| n.is_ascii_digit())
                    && chars[i + 1..]
                        .iter()
                        .find(|c| !c.is_ascii_digit())
                        .is_some_and(|&c| matches!(c, '"' | '″'));
                if is_measurement_base(prev)
                    && (!next.is_some_and(char::is_alphanumeric) || is_compound_measurement)
                {
                    out.push('′');
                } else if !*single_quote_open && prev.is_some_and(is_hebrew_letter) {
                    // Hebrew abbreviation / letter geresh (e.g. ר' -> ר׳, ג' -> ג׳).
                    out.push('\u{05F3}');
                } else {
                    let open_pos = prev.is_none_or(|p| {
                        p.is_whitespace()
                            || is_cjk_open_boundary(p)
                            || matches!(p, '(' | '[' | '{' | '—' | '–' | '“' | '«' | '„')
                    });
                    if open_pos && is_leading_elision(&chars[i + 1..]) {
                        out.push('’');
                    } else if open_pos {
                        *single_quote_open = true;
                        out.push('‘');
                    } else {
                        *single_quote_open = false;
                        out.push('’');
                    }
                }
            }
            ' ' if out.ends_with(' ') => {}
            other => out.push(other),
        }
        i += 1;
    }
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
        let n = replace_in_block(&mut blk, "—Basle, 1512", "—BASLE, 1512", true);
        assert_eq!(n, 1);
        assert_eq!(blk.plain_text(), "White Pigskin.—BASLE, 1512.");

        // Double-space spanning Text(" ") + LineBreak must match just like read_chapter shows.
        let mut lb_blk = Block::Paragraph(vec![
            Inline::Text("SERIES ".into()),
            Inline::LineBreak,
            Inline::Text("OF BOOKS".into()),
        ]);
        assert_eq!(lb_blk.plain_text(), "SERIES  OF BOOKS");
        assert_eq!(replace_in_block(&mut lb_blk, "  ", " ", true), 1);
        assert_eq!(lb_blk.plain_text(), "SERIES OF BOOKS");
    }

    #[test]
    fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
        let mut tricky = "İİK hello HELLO".to_string();
        let _ = replace_in_string(&mut tricky, "i", "X", false);
        let replaced = replace_in_string(&mut tricky, "hello", "world", false);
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
}
