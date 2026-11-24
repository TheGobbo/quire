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
    pub replacements: usize,
    pub affected_nodes: Vec<NodeId>,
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

/// Replaces the text of a single block (paragraph or heading) cleanly.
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
        _ => Err("cannot set plain text on a scene_break or nested blockquote directly".into()),
    }
}

/// Deletes a specific block (e.g. an inline scraper ad or Gutenberg header line).
pub fn delete_block(work: &mut Work, node_id: NodeId, block_index: usize) -> Result<(), String> {
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if block_index >= node.blocks.len() {
        return Err(format!("block index {block_index} out of bounds"));
    }
    node.blocks.remove(block_index);
    Ok(())
}

/// Deterministic find-and-replace across either specified nodes or the entire work.
pub fn replace_text(
    work: &mut Work,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    case_sensitive: bool,
) -> Result<ReplaceReport, String> {
    if find.is_empty() {
        return Err("find string must not be empty".into());
    }
    let mut replacements = 0usize;
    let mut affected_nodes = Vec::new();

    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        replacements: &mut usize,
        affected: &mut Vec<NodeId>,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let mut count = 0usize;
                count += replace_in_string(&mut node.title, find, replace, case_sensitive);
                for block in &mut node.blocks {
                    count += replace_in_block(block, find, replace, case_sensitive);
                }
                if count > 0 {
                    *replacements += count;
                    affected.push(node.id);
                }
            }
            walk(
                &mut node.children,
                scope,
                find,
                replace,
                case_sensitive,
                replacements,
                affected,
            );
        }
    }

    walk(
        &mut work.tree,
        scope,
        find,
        replace,
        case_sensitive,
        &mut replacements,
        &mut affected_nodes,
    );

    Ok(ReplaceReport {
        replacements,
        affected_nodes,
    })
}

/// Applies (or previews when `dry_run = true`) craft bookbinding smart typography cleanup:
/// - Straight quotes -> curly typographic quotes
/// - Fixes stray opening quotes inside contractions (e.g. `Person“s` -> `Person’s`)
/// - `--` / `---` -> em-dash `—`
/// - `...` -> ellipsis `…`
/// - Collapses repeated horizontal spaces
///
/// Returns exact counts plus up to 20 before/after sample diffs for transparent inspection.
pub fn apply_smart_typography(
    work: &mut Work,
    scope: Option<&[NodeId]>,
    dry_run: bool,
) -> TypographyCleanReport {
    const MAX_SAMPLES: usize = 20;
    let mut report = TypographyCleanReport {
        dry_run,
        blocks_modified: 0,
        titles_modified: 0,
        samples: Vec::new(),
    };

    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&[NodeId]>,
        dry_run: bool,
        report: &mut TypographyCleanReport,
    ) {
        for node in nodes {
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            if in_scope {
                let cleaned_title = smarten_text(&node.title);
                if cleaned_title != node.title {
                    if report.samples.len() < MAX_SAMPLES {
                        report.samples.push(TypographyDiffSample {
                            node_id: node.id,
                            block_index: None,
                            before: truncate_diff(&node.title, 140),
                            after: truncate_diff(&cleaned_title, 140),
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
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: truncate_diff(&before_text, 140),
                                after: truncate_diff(&clone.plain_text(), 140),
                            });
                        }
                        ch
                    } else {
                        let ch = smarten_block(block);
                        if ch && report.samples.len() < MAX_SAMPLES {
                            report.samples.push(TypographyDiffSample {
                                node_id: node.id,
                                block_index: Some(bidx),
                                before: truncate_diff(&before_text, 140),
                                after: truncate_diff(&block.plain_text(), 140),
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

    walk(&mut work.tree, scope, dry_run, &mut report);
    report
}

fn truncate_diff(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// Inspects nodes and surfaces suspected boilerplate (Project Gutenberg legal text,
/// webnovel scraper notes, generated HTML TOCs) without silently deleting anything.
pub fn detect_boilerplate(work: &Work) -> Vec<BoilerplateCandidate> {
    let mut out = Vec::new();
    for node in work.reading_order_nodes() {
        let title_low = node.title.to_ascii_lowercase();
        let sample: String = node
            .blocks
            .iter()
            .take(5)
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();

        let reason = if title_low.contains("gutenberg") || sample.contains("project gutenberg") {
            Some("Project Gutenberg boilerplate / license")
        } else if sample.contains("9kafe.com") || sample.contains("ebook from ") {
            Some("E-book scraper colophon / notes")
        } else if title_low == "table of contents" || title_low == "contents" {
            Some(
                "Source HTML Table of Contents (Quire can generate a print TOC with exact page numbers)",
            )
        } else if node.kind == NodeKind::FrontMatter && node.word_count() < 15 {
            Some("Sparse front-matter wrapper (e.g. cover image wrapper)")
        } else if node.kind == NodeKind::BackMatter {
            Some("Back matter / notes / transcriber note")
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
        Inline::Text(s) | Inline::Superscript(s) => {
            replace_in_string(s, find, replace, case_sensitive)
        }
        Inline::Emphasis(children) | Inline::Strong(children) => children
            .iter_mut()
            .map(|c| replace_in_inline(c, find, replace, case_sensitive))
            .sum(),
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
        // Map every lowercased char back to its originating byte span in `s` so we only
        // replace matches that start and end cleanly on original UTF-8 char boundaries.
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
        Inline::Text(s) | Inline::Superscript(s) => {
            let next = smarten_text(s);
            if next != *s {
                *s = next;
                true
            } else {
                false
            }
        }
        Inline::Emphasis(children) | Inline::Strong(children) => {
            let mut changed = false;
            for c in children {
                changed |= smarten_inline(c);
            }
            changed
        }
        Inline::LineBreak => false,
    }
}

pub fn smarten_text(input: &str) -> String {
    let s = input
        .replace("---", "—")
        .replace("--", "—")
        .replace("...", "…");

    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();

        match ch {
            '“' | '”'
                if prev.is_some_and(char::is_alphabetic)
                    && next.is_some_and(char::is_alphabetic) =>
            {
                out.push('’');
            }
            '"' => {
                let open =
                    prev.is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '[' | '—' | '‘'));
                out.push(if open { '“' } else { '”' });
            }
            '\'' => {
                let open =
                    prev.is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '[' | '—' | '“'));
                out.push(if open { '‘' } else { '’' });
            }
            ' ' if out.ends_with(' ') => {}
            other => out.push(other),
        }
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smarten_fixes_lotm_quote_glitch_and_dashes() {
        assert_eq!(
            smarten_text("An Ordinary Person“s Daily Life -- \"hello\"..."),
            "An Ordinary Person’s Daily Life — “hello”…"
        );
    }

    #[test]
    fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
        // 'İ' (2 bytes) lowercases to "i\u{307}" (3 bytes), 'K' (3 bytes) lowercases to "k" (1 byte),
        // making `s.len() == s.to_lowercase().len()` while byte offsets diverge.
        let mut tricky = "İİK hello HELLO".to_string();
        let _ = replace_in_string(&mut tricky, "i", "X", false);
        let replaced = replace_in_string(&mut tricky, "hello", "world", false);
        assert_eq!(replaced, 2);
        assert!(tricky.ends_with("world world"));
    }
}
