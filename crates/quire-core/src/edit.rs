use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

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

/// Replaces the text of a single block (paragraph, heading, or image caption) cleanly.
pub fn edit_block_text(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: String,
) -> Result<(), String> {
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    let block = node
        .blocks
        .get_mut(block_index)
        .ok_or_else(|| format!("block index {block_index} out of bounds"))?;

    match block {
        Block::Paragraph(inlines) => {
            *inlines = vec![Inline::Text(new_text)];
            Ok(())
        }
        Block::Heading { content, .. } => {
            *content = vec![Inline::Text(new_text)];
            Ok(())
        }
        Block::Image { caption, .. } => {
            *caption = if new_text.trim().is_empty() {
                None
            } else {
                Some(new_text)
            };
            Ok(())
        }
        _ => Err(
            "cannot set plain text on a scene_break, table, or nested blockquote directly".into(),
        ),
    }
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

    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        dry_run: bool,
        report: &mut TypographyCleanReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let cleaned_title = smarten_text(&node.title);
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
                        let ch = smarten_block(&mut clone);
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
                        let ch = smarten_block(block);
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
            walk(&mut node.children, scope, dry_run, report);
        }
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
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
            && (!has_images || is_cover_title(&title_low))
        {
            Some("Sparse front-matter wrapper (e.g. cover image wrapper)")
        } else if title_low.contains("transcriber") || title_low == "notes" {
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
        } => inlines
            .iter_mut()
            .map(|i| replace_in_inline(i, find, replace, case_sensitive))
            .sum(),
        Block::BlockQuote(blocks) => blocks
            .iter_mut()
            .map(|b| replace_in_block(b, find, replace, case_sensitive))
            .sum(),
        Block::List { items, .. } => items
            .iter_mut()
            .map(|item| {
                item.iter_mut()
                    .map(|i| replace_in_inline(i, find, replace, case_sensitive))
                    .sum::<usize>()
            })
            .sum(),
        Block::Table { headers, rows } => {
            let mut total = 0;
            for cell in headers {
                for i in cell {
                    total += replace_in_inline(i, find, replace, case_sensitive);
                }
            }
            for row in rows {
                for cell in row {
                    for i in cell {
                        total += replace_in_inline(i, find, replace, case_sensitive);
                    }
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

fn replace_in_inline(
    inline: &mut Inline,
    find: &str,
    replace: &str,
    case_sensitive: bool,
) -> usize {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
            replace_in_string(s, find, replace, case_sensitive)
        }
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            children
                .iter_mut()
                .map(|c| replace_in_inline(c, find, replace, case_sensitive))
                .sum()
        }
        Inline::LineBreak => 0,
    }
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

fn smarten_block(block: &mut Block) -> bool {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => {
            let mut changed = false;
            for i in inlines {
                changed |= smarten_inline(i);
            }
            changed
        }
        Block::BlockQuote(blocks) => {
            let mut changed = false;
            for b in blocks {
                changed |= smarten_block(b);
            }
            changed
        }
        Block::List { items, .. } => {
            let mut changed = false;
            for item in items {
                for i in item {
                    changed |= smarten_inline(i);
                }
            }
            changed
        }
        Block::Table { headers, rows } => {
            let mut changed = false;
            for cell in headers {
                for i in cell {
                    changed |= smarten_inline(i);
                }
            }
            for row in rows {
                for cell in row {
                    for i in cell {
                        changed |= smarten_inline(i);
                    }
                }
            }
            changed
        }
        Block::Image {
            caption: Some(c), ..
        } => {
            let next = smarten_text(c);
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

fn smarten_inline(inline: &mut Inline) -> bool {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
            let next = smarten_text(s);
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
                changed |= smarten_inline(c);
            }
            changed
        }
        Inline::LineBreak => false,
    }
}

/// Craft smart-typography normalizer.
/// - Converts `--`/`---` → `—` and `...` → `…`
/// - Converts doubled ASCII apostrophes `''` → `"` before curling
/// - Preserves measurements after digits (`12"` → `12″`, `5'` → `5′`)
/// - Recognizes leading elision apostrophes (`'90s`, `'tis`, `'twas`, `'em`, `'n'`, `'til`, `'cause`)
/// - Fixes stray curly quotes inside contractions (`Person“s` → `Person’s`)
/// - Guaranteed idempotent: `smarten_text(&smarten_text(s)) == smarten_text(s)`
pub fn smarten_text(input: &str) -> String {
    let s = input
        .replace("---", "—")
        .replace("--", "—")
        .replace("...", "…")
        .replace("''", "\"");

    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();

        match ch {
            // Fix stray curly quote trapped inside a contraction (e.g. `Person“s` -> `Person’s`),
            // ONLY when the trailing word is a real contraction suffix (`s`, `t`, `d`, `m`, `re`, `ve`, `ll`),
            // so malformed titles like `Mysterious”Philosopher”` stay idempotent instead of degrading.
            '“' | '”'
                if prev.is_some_and(char::is_alphabetic)
                    && is_contraction_suffix(&chars[i + 1..]) =>
            {
                out.push('’');
            }
            '"' => {
                if is_measurement_base(prev) && !next.is_some_and(char::is_alphanumeric) {
                    out.push('″');
                } else {
                    let next_closes = next.is_none_or(|n| {
                        n.is_whitespace()
                            || matches!(n, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')
                    });
                    let open = !next_closes
                        && prev.is_none_or(|p| {
                            p.is_whitespace()
                                || matches!(p, '(' | '[' | '{' | '—' | '–' | '‘' | ':')
                        });
                    out.push(if open { '“' } else { '”' });
                }
            }
            '\'' => {
                if is_measurement_base(prev) && !next.is_some_and(char::is_alphanumeric) {
                    out.push('′');
                } else {
                    let open_pos = prev.is_none_or(|p| {
                        p.is_whitespace() || matches!(p, '(' | '[' | '{' | '—' | '–' | '“')
                    });
                    if open_pos && is_leading_elision(&chars[i + 1..]) {
                        out.push('’');
                    } else {
                        out.push(if open_pos { '‘' } else { '’' });
                    }
                }
            }
            ' ' if out.ends_with(' ') => {}
            other => out.push(other),
        }
        i += 1;
    }

    out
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
    // Common English leading-apostrophe elisions: `'tis`, `'twas`, `'twere`, `'em`, `'til`, `'cause`, `'round`, `'n'`
    let word: String = rest.iter().take_while(|c| c.is_alphabetic()).collect();
    let low = word.to_ascii_lowercase();
    if low == "n" && rest.get(1) == Some(&'\'') {
        return true;
    }
    matches!(
        low.as_str(),
        "tis" | "twas" | "twere" | "twill" | "twould" | "em" | "til" | "cause" | "round" | "neath"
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

        // Strict idempotency on tricky / already-malformed inputs
        for sample in [
            "The Mysterious\"Philosopher\"",
            "29:\"Jobs\"",
            "Cut 12\" x 5' 6\" board -- '90s 'tis ''hello''...",
            "An Ordinary Person“s Daily Life",
        ] {
            let once = smarten_text(sample);
            let twice = smarten_text(&once);
            assert_eq!(once, twice, "smarten_text not idempotent on: {sample}");
        }
    }

    #[test]
    fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
        let mut tricky = "İİK hello HELLO".to_string();
        let _ = replace_in_string(&mut tricky, "i", "X", false);
        let replaced = replace_in_string(&mut tricky, "hello", "world", false);
        assert_eq!(replaced, 2);
        assert!(tricky.ends_with("world world"));
    }
}
