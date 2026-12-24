use std::collections::HashMap;

use crate::importer::outline::{OutlineItem, split_heading_title_and_footnotes};
use crate::importer::postprocess::{is_text_scene_break, strip_leading_list_bullet};
use crate::importer::{ImportContext, ImportError};
use crate::model::{
    Block, Inline, NodeKind, code_language_hint, expanded_tabs_len, preformatted_inlines,
};
use crate::policy::{MAX_FOOTNOTE_DEFS, MAX_TABLE_COLUMNS};
use crate::warning_classify::{StructuredWarning, WarningDetail};

use super::inlines::parse_standalone_md_image;
use super::{MAX_QUOTE_DEPTH, MdParseState};

pub(super) fn prescan_footnotes(lines: &[&str]) -> (HashMap<String, String>, Vec<bool>) {
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut consumed = vec![false; lines.len()];
    let mut i = 0usize;
    let mut active_fence: Option<(char, usize)> = None;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fch, flen)) = active_fence {
            if is_closing_fence(line, fch, flen) {
                active_fence = None;
            }
            i += 1;
            continue;
        }
        if let Some((fch, flen)) = parse_opening_fence(line) {
            active_fence = Some((fch, flen));
            i += 1;
            continue;
        }

        if let Some((id, first_rest)) = parse_footnote_def_start(line) {
            consumed[i] = true;
            let mut body_parts: Vec<String> = Vec::new();
            let trimmed_first = first_rest.trim();
            if !trimmed_first.is_empty() {
                body_parts.push(trimmed_first.to_string());
            }
            i += 1;
            // Collect indented continuation lines (4 spaces or leading tab), including blank
            // lines that are followed by further indented continuation lines.
            while i < lines.len() {
                if let Some(cont) = strip_footnote_continuation(lines[i]) {
                    consumed[i] = true;
                    let t = cont.trim();
                    if !t.is_empty() {
                        body_parts.push(t.to_string());
                    }
                    i += 1;
                } else if lines[i].trim().is_empty() {
                    let mut look = i + 1;
                    while look < lines.len() && lines[look].trim().is_empty() {
                        look += 1;
                    }
                    if look < lines.len() && strip_footnote_continuation(lines[look]).is_some() {
                        for slot in &mut consumed[i..look] {
                            *slot = true;
                        }
                        i = look;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if defs.len() < MAX_FOOTNOTE_DEFS {
                let body = body_parts.join("\n");
                defs.entry(id).or_insert(body);
            }
            continue;
        }
        i += 1;
    }

    (defs, consumed)
}

fn parse_footnote_def_start(line: &str) -> Option<(String, &str)> {
    let trimmed = strip_up_to_3_spaces(line)?;
    let after = trimmed.strip_prefix("[^")?;
    let search_bytes = &after.as_bytes()[..after.len().min(130)];
    let close = search_bytes.windows(2).position(|w| w == b"]:")?;
    let label = &after[..close];
    if label.is_empty()
        || label.len() > 128
        || label
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return None;
    }
    Some((label.to_string(), &after[close + 2..]))
}

fn strip_footnote_continuation(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix('\t') {
        Some(rest)
    } else {
        line.strip_prefix("    ")
    }
}

pub(super) fn is_standalone_html_comment(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("<!--") else {
        return false;
    };
    let Some(close_pos) = rest.find("-->") else {
        return false;
    };
    close_pos + 3 == rest.len()
}

/// Returns `true` when `line` starts a multi-line HTML comment block (`<!--` without a closing
/// `-->` on the same line).
fn starts_multiline_html_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix("<!--") else {
        return false;
    };
    !rest.contains("-->")
}

fn parse_quire_kind_comment(line: &str) -> Option<NodeKind> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let val = inner.strip_prefix("quire:kind=")?.trim();
    match val {
        "front_matter" => Some(NodeKind::FrontMatter),
        "back_matter" => Some(NodeKind::BackMatter),
        "chapter" => Some(NodeKind::Chapter),
        _ => None,
    }
}

fn outline_block(block: Block) -> OutlineItem {
    OutlineItem::Block {
        block,
        align_explicit: false,
    }
}

impl<'a> MdParseState<'a> {
    fn emit_heading(
        &mut self,
        level: u8,
        raw_text: &str,
        depth: usize,
        out: &mut Vec<OutlineItem>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<(), ImportError> {
        let stripped = strip_pandoc_heading_attrs(raw_text);
        let mut pending_imgs = Vec::new();
        let inlines = self.parse_inlines(stripped, 0, &mut pending_imgs, ctx)?;
        let (plain, footnotes) = split_heading_title_and_footnotes(&inlines);
        let had_imgs = !pending_imgs.is_empty();
        if !plain.is_empty() || (depth == 0 && !had_imgs) {
            ctx.content_budget.add_blocks(1)?;
            out.push(OutlineItem::Heading {
                level,
                title: plain,
                inlines,
                align: None,
                explicit_kind: None,
                footnotes,
            });
        }
        for img in pending_imgs {
            ctx.content_budget.add_blocks(1)?;
            out.push(outline_block(img));
        }
        Ok(())
    }

    pub(super) fn parse_blocks(
        &mut self,
        lines: &[&str],
        consumed: Option<&[bool]>,
        depth: usize,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<OutlineItem>, ImportError> {
        let mut out: Vec<OutlineItem> = Vec::new();
        let mut i = 0usize;

        while i < lines.len() {
            if consumed.is_some_and(|c| c[i]) {
                i += 1;
                continue;
            }
            let line = lines[i];
            if line.trim().is_empty() {
                i += 1;
                continue;
            }

            // 1. Fenced code block (``` or ~~~) -> Preformatted, language from the info string.
            if let Some((fch, flen)) = parse_opening_fence(line) {
                let fence_indent = line.bytes().take_while(|&b| b == b' ').count();
                let info = strip_up_to_3_spaces(line).map_or("", |s| &s[flen..]);
                let language = code_language_hint(info);
                i += 1;
                let mut code_lines: Vec<&str> = Vec::new();
                while i < lines.len() {
                    if is_closing_fence(lines[i], fch, flen) {
                        i += 1;
                        break;
                    }
                    let code = strip_fence_indent(lines[i], fence_indent);
                    // Tabs expand to spaces when the block is built; every byte they add is
                    // charged before then.
                    ctx.content_budget.add_text_words(code)?;
                    ctx.content_budget
                        .add_text_bytes(expanded_tabs_len(code).saturating_sub(code.len()))?;
                    code_lines.push(code);
                    i += 1;
                }
                let content = preformatted_inlines(&code_lines);
                if !content.is_empty() {
                    ctx.content_budget.add_blocks(1)?;
                    ctx.content_budget.add_inlines(content.len())?;
                    out.push(outline_block(Block::Preformatted { content, language }));
                }
                continue;
            }

            // 1b. Standalone HTML comment (`<!-- quire:kind=... -->` or editorial note).
            if depth == 0 && is_standalone_html_comment(line) {
                if let Some(kind) = parse_quire_kind_comment(line)
                    && let Some(OutlineItem::Heading { explicit_kind, .. }) = out.last_mut()
                    && explicit_kind.is_none()
                {
                    *explicit_kind = Some(kind);
                }
                i += 1;
                continue;
            }

            // 1c. Multi-line HTML comment block (`<!--\n...\n-->`).
            if starts_multiline_html_comment(line) {
                i += 1;
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let cur = lines[i];
                    i += 1;
                    if cur.contains("-->") {
                        break;
                    }
                }
                continue;
            }

            // 2. ATX Heading (#..######) with parse-time Pandoc `{#id .class}` stripping.
            if let Some((level, raw_text)) = parse_atx_heading(line) {
                self.emit_heading(level, raw_text, depth, &mut out, ctx)?;
                i += 1;
                continue;
            }

            // 3. Thematic break (---, ***, ___).
            if is_thematic_break(line) {
                ctx.content_budget.add_blocks(1)?;
                out.push(outline_block(Block::SceneBreak));
                i += 1;
                continue;
            }

            // 4. Blockquote (`> `).
            if parse_blockquote_line(line).is_some() {
                let mut q_lines: Vec<&str> = Vec::new();
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    if let Some(inner) = parse_blockquote_line(lines[i]) {
                        q_lines.push(inner);
                        i += 1;
                    } else {
                        break;
                    }
                }
                if depth < MAX_QUOTE_DEPTH {
                    let inner_md = self.parse_blocks(&q_lines, None, depth + 1, ctx)?;
                    let inner_blocks: Vec<Block> = inner_md
                        .into_iter()
                        .filter_map(|mb| match mb {
                            OutlineItem::Heading { level, inlines, .. } => (!inlines.is_empty())
                                .then(|| Block::heading(level.clamp(2, 6), inlines)),
                            OutlineItem::Block { block, .. } => Some(block),
                        })
                        .collect();
                    if !inner_blocks.is_empty() {
                        ctx.content_budget.add_blocks(1)?;
                        out.push(outline_block(Block::BlockQuote(inner_blocks)));
                    }
                } else {
                    // Beyond max nesting depth, strip remaining `>` prefixes and emit plain paragraph.
                    let flat: Vec<&str> = q_lines
                        .into_iter()
                        .map(|l| l.trim_start_matches(['>', ' ']))
                        .filter(|l| !l.trim().is_empty())
                        .collect();
                    if !flat.is_empty() {
                        let mut pending_imgs = Vec::new();
                        let inlines = self.parse_paragraph_lines(&flat, &mut pending_imgs, ctx)?;
                        if !inlines.is_empty() {
                            ctx.content_budget.add_blocks(1)?;
                            out.push(outline_block(Block::paragraph(inlines)));
                        }
                        for img in pending_imgs {
                            ctx.content_budget.add_blocks(1)?;
                            out.push(outline_block(img));
                        }
                    }
                }
                continue;
            }

            // 5. GFM Pipe Table (header row with `|` + delimiter row).
            if i + 1 < lines.len()
                && consumed.is_none_or(|c| !c[i + 1])
                && let Some(col_count) = detect_gfm_table(lines[i], lines[i + 1])
            {
                let effective_cols = col_count.min(MAX_TABLE_COLUMNS);
                if col_count > MAX_TABLE_COLUMNS {
                    ctx.warnings
                        .push_structured_summary(StructuredWarning::from(
                            WarningDetail::MarkdownComplexTableTruncated {
                                original_columns: col_count,
                                max_columns: MAX_TABLE_COLUMNS,
                            },
                        ));
                }
                let mut table_imgs: Vec<Block> = Vec::new();
                ctx.content_budget.add_blocks(1)?;
                ctx.content_budget.add_inlines(effective_cols.max(1))?;
                let raw_headers = split_table_row_capped(lines[i], effective_cols);
                let mut headers: Vec<Vec<Inline>> = Vec::with_capacity(effective_cols);
                for c in 0..effective_cols {
                    let cell = raw_headers.get(c).map(String::as_str).unwrap_or("");
                    headers.push(self.parse_inlines(cell.trim(), 0, &mut table_imgs, ctx)?);
                }
                i += 2;
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let row_line = lines[i];
                    if row_line.trim().is_empty()
                        || !row_line.contains('|')
                        || parse_atx_heading(row_line).is_some()
                        || parse_opening_fence(row_line).is_some()
                        || parse_blockquote_line(row_line).is_some()
                    {
                        break;
                    }
                    // Bill every parsed row and its full rendered column footprint against
                    // `ImportContentBudget` without padding short/blank `|` rows in memory
                    // (Typst `emit_table` handles jagged rows cleanly).
                    ctx.content_budget.add_blocks(1)?;
                    ctx.content_budget.add_inlines(effective_cols.max(1))?;
                    let raw_cells = split_table_row_capped(row_line, effective_cols);
                    let row_len = raw_cells.len().min(effective_cols);
                    let mut row: Vec<Vec<Inline>> = Vec::with_capacity(row_len);
                    for cell in raw_cells.iter().take(row_len) {
                        row.push(self.parse_inlines(cell.trim(), 0, &mut table_imgs, ctx)?);
                    }
                    rows.push(row);
                    i += 1;
                }
                out.push(outline_block(Block::Table { headers, rows }));
                for img in table_imgs {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(img));
                }
                continue;
            }

            // 6. Lists (unordered `- `, `* `, `+ ` or ordered `1. `, `1) `).
            if let Some(first_item) = parse_list_marker(line)
                && first_item.indent <= 3
            {
                let ordered = first_item.ordered;
                let start_number = first_item.start_number;
                let base_indent = first_item.indent;
                let mut raw_items: Vec<Vec<String>> = vec![vec![first_item.rest.to_string()]];
                i += 1;

                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let cur = lines[i];
                    if cur.trim().is_empty() {
                        // A blank line ends the list unless immediately followed by another item
                        // of the same list (loose list) or an indented nested list item.
                        let mut look = i + 1;
                        while look < lines.len()
                            && consumed.is_none_or(|c| !c[look])
                            && lines[look].trim().is_empty()
                        {
                            look += 1;
                        }
                        if look < lines.len()
                            && consumed.is_none_or(|c| !c[look])
                            && !is_thematic_break(lines[look])
                            && let Some(next_item) = parse_list_marker(lines[look])
                            && (next_item.indent >= base_indent + 2
                                || (next_item.indent <= base_indent + 1
                                    && next_item.ordered == ordered))
                        {
                            i = look;
                            continue;
                        }
                        break;
                    }
                    if is_thematic_break(cur)
                        || parse_atx_heading(cur).is_some()
                        || parse_opening_fence(cur).is_some()
                        || parse_blockquote_line(cur).is_some()
                    {
                        break;
                    }
                    if let Some(next_item) = parse_list_marker(cur) {
                        if next_item.indent >= base_indent + 2 {
                            self.stats.nested_lists_flattened += 1;
                            raw_items.push(vec![next_item.rest.to_string()]);
                            i += 1;
                            continue;
                        }
                        if next_item.ordered == ordered && next_item.indent <= 3 {
                            raw_items.push(vec![next_item.rest.to_string()]);
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    // Space- or tab-indented continuation line joins the current list item.
                    if cur.starts_with(' ') || cur.starts_with('\t') {
                        if let Some(last) = raw_items.last_mut() {
                            last.push(cur.trim().to_string());
                        }
                        i += 1;
                        continue;
                    }
                    break;
                }

                let mut parsed_items: Vec<Vec<Inline>> = Vec::with_capacity(raw_items.len());
                let mut list_images: Vec<Block> = Vec::new();
                for item_lines in raw_items {
                    let refs: Vec<&str> = item_lines.iter().map(String::as_str).collect();
                    let mut inlines = self.parse_paragraph_lines(&refs, &mut list_images, ctx)?;
                    strip_leading_list_bullet(&mut inlines);
                    if !inlines.is_empty() {
                        parsed_items.push(inlines);
                    }
                }
                if !parsed_items.is_empty() {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(if ordered {
                        Block::ordered_list(parsed_items, start_number, None)
                    } else {
                        Block::list(false, parsed_items)
                    }));
                }
                for img in list_images {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(img));
                }
                continue;
            }

            // 7. Paragraph or Setext heading (`===` / `---`).
            //    Note: leading tabs / 4-space indents stay normal manuscript prose!
            let mut para_lines: Vec<&str> = vec![line];
            i += 1;
            let mut setext_level: Option<u8> = None;

            while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                let cur = lines[i];
                if cur.trim().is_empty() {
                    break;
                }
                if let Some(lvl) = parse_setext_underline(cur) {
                    setext_level = Some(lvl);
                    i += 1;
                    break;
                }
                if parse_opening_fence(cur).is_some()
                    || (depth == 0 && is_standalone_html_comment(cur))
                    || starts_multiline_html_comment(cur)
                    || parse_atx_heading(cur).is_some()
                    || is_thematic_break(cur)
                    || parse_blockquote_line(cur).is_some()
                    || parse_list_marker(cur).is_some_and(|m| m.can_interrupt_paragraph())
                {
                    break;
                }
                if i + 1 < lines.len()
                    && consumed.is_none_or(|c| !c[i + 1])
                    && detect_gfm_table(cur, lines[i + 1]).is_some()
                {
                    break;
                }
                para_lines.push(cur);
                i += 1;
            }

            if let Some(lvl) = setext_level {
                let joined = para_lines
                    .iter()
                    .map(|l| l.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.emit_heading(lvl, &joined, depth, &mut out, ctx)?;
                continue;
            }

            // Check standalone single-image paragraph (`![alt](src "caption")`).
            if para_lines.len() == 1
                && let Some((alt, src, caption)) = parse_standalone_md_image(para_lines[0].trim())
            {
                if let Some(img_block) = self.ingest_md_image(&alt, &src, caption, ctx)? {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(img_block));
                }
                continue;
            }

            let mut pending_imgs = Vec::new();
            for &pl in &para_lines {
                if strip_up_to_3_spaces(pl).is_some_and(|s| s.starts_with(":::")) {
                    self.stats.record_unsupported_markup(":::");
                }
            }
            let inlines = self.parse_paragraph_lines(&para_lines, &mut pending_imgs, ctx)?;
            if !inlines.is_empty() {
                let mut plain = String::new();
                for inl in &inlines {
                    inl.plain_text(&mut plain);
                }
                if inlines.len() == 1
                    && matches!(&inlines[0], Inline::Text(_))
                    && is_text_scene_break(&plain)
                {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(Block::SceneBreak));
                } else {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(outline_block(Block::paragraph(inlines)));
                }
            }
            for img in pending_imgs {
                ctx.content_budget.add_blocks(1)?;
                out.push(outline_block(img));
            }
        }

        Ok(out)
    }
}

pub(super) fn strip_pandoc_heading_attrs(s: &str) -> &str {
    let trimmed = s.trim();
    if let Some(open) = trimmed.rfind('{')
        && trimmed.ends_with('}')
    {
        let trailing_bs = trimmed[..open]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        if trailing_bs.is_multiple_of(2) {
            let inner = trimmed[open + 1..trimmed.len() - 1].trim();
            if is_pandoc_attr_list(inner) {
                return trimmed[..open].trim_end();
            }
        }
    }
    trimmed
}

pub(super) fn is_pandoc_attr_list(inner: &str) -> bool {
    if inner.is_empty() {
        return false;
    }
    let bytes = inner.as_bytes();
    let mut i = 0;
    let mut count = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut has_eq = false;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            if bytes[i] == b'=' {
                has_eq = true;
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                    let quote = bytes[i];
                    i += 1;
                    while i < bytes.len() && bytes[i] != quote {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                        }
                        i += 1;
                    }
                    if i >= bytes.len() {
                        return false;
                    }
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        let token = &bytes[start..i];
        let is_unnumbered_shorthand = token == b"-";
        let valid_id_or_class = matches!(token[0], b'#' | b'.')
            && token.len() > 1
            && (token[1].is_ascii_alphabetic() || token[1] == b'_' || token[1] >= 0x80);
        let valid_kv = has_eq
            && token.iter().position(|&b| b == b'=').is_some_and(|eq_pos| {
                eq_pos > 0
                    && (token[0].is_ascii_alphabetic() || token[0] == b'_')
                    && token[..eq_pos]
                        .iter()
                        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
            });
        if !is_unnumbered_shorthand && !valid_id_or_class && !valid_kv {
            return false;
        }
        count += 1;
    }
    count > 0
}

/// Removes up to `indent` leading spaces from a fenced code line: CommonMark strips the opening
/// fence's own indentation from each content line.
fn strip_fence_indent(line: &str, indent: usize) -> &str {
    let strip = line.bytes().take(indent).take_while(|&b| b == b' ').count();
    &line[strip..]
}

fn strip_up_to_3_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take(4).take_while(|&b| b == b' ').count();
    if spaces > 3 || line.starts_with('\t') {
        return None;
    }
    Some(&line[spaces..])
}

fn parse_opening_fence(line: &str) -> Option<(char, usize)> {
    let s = strip_up_to_3_spaces(line)?;
    let first = s.as_bytes().first().copied()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = s.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    let rest = &s[count..];
    // Backtick info strings cannot contain backticks (CommonMark).
    if first == b'`' && rest.contains('`') {
        return None;
    }
    Some((first as char, count))
}

fn is_closing_fence(line: &str, fch: char, min_len: usize) -> bool {
    let Some(s) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let count = s.bytes().take_while(|&b| b == fch as u8).count();
    count >= min_len && s[count..].trim().is_empty()
}

fn parse_atx_heading(line: &str) -> Option<(u8, &str)> {
    let s = strip_up_to_3_spaces(line)?;
    let hashes = s.bytes().take(7).take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &s[hashes..];
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let mut content = after.trim();
    // Strip optional closing sequence of `#`s preceded by whitespace (CommonMark).
    let without_trailing = content.trim_end_matches('#');
    if without_trailing.len() < content.len()
        && (without_trailing.is_empty()
            || without_trailing.ends_with(' ')
            || without_trailing.ends_with('\t'))
    {
        content = without_trailing.trim_end();
    }
    Some((hashes as u8, content))
}

fn parse_setext_underline(line: &str) -> Option<u8> {
    let s = strip_up_to_3_spaces(line)?.trim_end();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b == b'=') {
        Some(1)
    } else if s.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

fn is_thematic_break(line: &str) -> bool {
    let Some(s) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let mut marker: Option<u8> = None;
    let mut count = 0usize;
    for b in s.bytes() {
        if b == b' ' || b == b'\t' {
            continue;
        }
        if matches!(b, b'-' | b'*' | b'_') {
            if let Some(m) = marker {
                if m != b {
                    return false;
                }
            } else {
                marker = Some(b);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_blockquote_line(line: &str) -> Option<&str> {
    let s = strip_up_to_3_spaces(line)?;
    let rest = s.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

struct ListMarker<'a> {
    indent: usize,
    ordered: bool,
    start_number: Option<u32>,
    rest: &'a str,
}

impl ListMarker<'_> {
    /// CommonMark §5.2: a non-empty unordered list item or an ordered list item starting at `1`
    /// with at most 3 spaces of indentation can interrupt a paragraph.
    fn can_interrupt_paragraph(&self) -> bool {
        self.indent <= 3 && !self.rest.is_empty() && (!self.ordered || self.start_number == Some(1))
    }
}

fn parse_list_marker(line: &str) -> Option<ListMarker<'_>> {
    let mut indent = 0usize;
    let mut idx = 0usize;
    for b in line.bytes() {
        if b == b' ' {
            indent += 1;
            idx += 1;
        } else if b == b'\t' {
            indent += 4;
            idx += 1;
        } else {
            break;
        }
    }
    let s = &line[idx..];
    if let Some(first) = s.as_bytes().first().copied()
        && matches!(first, b'-' | b'*' | b'+')
        && s.as_bytes()
            .get(1)
            .is_some_and(|&c| c == b' ' || c == b'\t')
    {
        return Some(ListMarker {
            indent,
            ordered: false,
            start_number: None,
            rest: s[2..].trim_start(),
        });
    }
    let digits = s
        .bytes()
        .take(10)
        .take_while(|b| b.is_ascii_digit())
        .count();
    if (1..=9).contains(&digits)
        && s.as_bytes()
            .get(digits)
            .is_some_and(|&c| c == b'.' || c == b')')
        && s.as_bytes()
            .get(digits + 1)
            .is_some_and(|&c| c == b' ' || c == b'\t')
    {
        return Some(ListMarker {
            indent,
            ordered: true,
            start_number: s[..digits].parse::<u32>().ok(),
            rest: s[digits + 2..].trim_start(),
        });
    }
    None
}

fn strip_table_outer_pipes(line: &str) -> &str {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|') {
        let trailing_slashes = rest.bytes().rev().take_while(|&b| b == b'\\').count();
        if trailing_slashes.is_multiple_of(2) {
            s = rest;
        }
    }
    s
}

struct TableCellIter<'a> {
    s: &'a str,
    pos: usize,
    done: bool,
}

impl<'a> TableCellIter<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            s: strip_table_outer_pipes(line),
            pos: 0,
            done: false,
        }
    }
}

impl<'a> Iterator for TableCellIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.done {
            return None;
        }
        let bytes = self.s.as_bytes();
        let start = self.pos;
        let mut i = start;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'|' {
                i += 2;
                continue;
            }
            if bytes[i] == b'|' {
                self.pos = i + 1;
                return Some(&self.s[start..i]);
            }
            i += 1;
        }
        self.done = true;
        Some(&self.s[start..])
    }
}

struct DelimCellIter<'a> {
    bytes: &'a [u8],
    pos: usize,
    done: bool,
}

impl<'a> DelimCellIter<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            bytes: strip_table_outer_pipes(line).as_bytes(),
            pos: 0,
            done: false,
        }
    }

    /// Scans the next delimiter cell without allocation, failing immediately on the first invalid
    /// byte (`Some(false)`) or returning `Some(true)` for a valid `:?-+:?` cell, or `None` at EOF.
    fn next_valid(&mut self) -> Option<bool> {
        if self.done {
            return None;
        }
        // State: 0 = leading ws, 1 = leading `:`, 2 = `-` run, 3 = trailing `:`, 4 = trailing ws.
        let mut state = 0u8;
        let mut i = self.pos;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            if b == b'|' {
                self.pos = i + 1;
                return Some(state >= 2);
            }
            match state {
                0 => match b {
                    b' ' | b'\t' => {}
                    b':' => state = 1,
                    b'-' => state = 2,
                    _ => return Some(false),
                },
                1 => {
                    if b == b'-' {
                        state = 2;
                    } else {
                        return Some(false);
                    }
                }
                2 => match b {
                    b'-' => {}
                    b':' => state = 3,
                    b' ' | b'\t' => state = 4,
                    _ => return Some(false),
                },
                3 | 4 => match b {
                    b' ' | b'\t' => state = 4,
                    _ => return Some(false),
                },
                _ => return Some(false),
            }
            i += 1;
        }
        self.done = true;
        Some(state >= 2)
    }
}

pub(super) fn detect_gfm_table(header_line: &str, delim_line: &str) -> Option<usize> {
    let delim_trimmed = delim_line.trim();
    if !matches!(delim_trimmed.as_bytes().first(), Some(b'|' | b'-' | b':')) {
        return None;
    }
    let mut delim_iter = DelimCellIter::new(delim_line);
    if delim_iter.next_valid() != Some(true) {
        return None;
    }
    if !header_line.contains('|') {
        return None;
    }
    let mut header_iter = TableCellIter::new(header_line);
    header_iter.next()?;
    let mut cols = 1usize;
    loop {
        match (delim_iter.next_valid(), header_iter.next()) {
            (Some(true), Some(_)) => {
                cols += 1;
            }
            (None, None) => break,
            _ => return None,
        }
    }
    // Require explicit `|` on delimiter row when single-column so `a | b\n---` is not misread.
    if cols == 1 && !delim_line.contains('|') {
        return None;
    }
    Some(cols)
}

fn split_table_row_capped(line: &str, max_cells: usize) -> Vec<String> {
    let s = strip_table_outer_pipes(line);
    let mut cells = Vec::with_capacity(max_cells.min(MAX_TABLE_COLUMNS));
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
        } else if c == '|' {
            cells.push(std::mem::take(&mut cur));
            if cells.len() >= max_cells {
                return cells;
            }
        } else {
            cur.push(c);
        }
    }
    if cells.len() < max_cells {
        cells.push(cur);
    }
    cells
}
