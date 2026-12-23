//! Clean Markdown (`.md` or `.zip` with `images/*`) exporter.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::SessionError;
use crate::importer::postprocess::classify_node;
use crate::model::{
    AssetId, Inline, NodeKind, OrderedListStyle, PageDirection, Project, SourceWritingMode, Work,
    normalize_inlines, split_inline_lines,
};

use super::{
    BoundedZipWriter, ExportBlock, ExportManuscriptArgs, ExportManuscriptFormat, ExportNode,
    ManuscriptExportResult, canonical_export_image_mime_ext, charge_export_bytes, export_binding,
    is_already_compressed_mime, is_export_horizontal_rtl, resolve_export_blocks,
    resolve_export_selection,
};

struct MdImageEntry<'a> {
    filename: String,
    mime: &'static str,
    bytes: &'a [u8],
}

struct MdBuildCtx<'a> {
    work: &'a Work,
    project: &'a Project,
    bundle_images: bool,
    include_hidden_images: bool,
    containerized: bool,
    out: String,
    footnotes: Vec<Vec<Inline>>,
    images: Vec<MdImageEntry<'a>>,
    image_map: HashMap<AssetId, usize>,
    total_bytes_budget: usize,
    max_total_bytes: usize,
    omitted_assets: HashSet<AssetId>,
    omitted_asset_warnings: Vec<StructuredWarning>,
    hidden_images_omitted: usize,
    images_omitted_unbundled: usize,
    containers_flattened: usize,
    preformatted_flattened: usize,
    /// Paragraphs and headings whose alignment Markdown cannot hold.
    alignment_dropped: usize,
    /// Ordered lists numbered with letters or Roman numerals, which Markdown writes as digits.
    list_numbering_dropped: usize,
    /// Tables with no header row, whose first row becomes the header that GFM requires.
    table_header_added: usize,
}

impl<'a> MdBuildCtx<'a> {
    fn charge_bytes(&mut self, len: usize) -> Result<(), SessionError> {
        charge_export_bytes(&mut self.total_bytes_budget, self.max_total_bytes, len)
    }

    fn check_out_growth(&mut self, before: usize) -> Result<(), SessionError> {
        self.charge_bytes(self.out.len().saturating_sub(before))
    }

    fn record_omitted_asset(&mut self, asset_id: &AssetId, reason: &str) {
        if self.omitted_assets.insert(asset_id.clone()) {
            self.omitted_asset_warnings
                .push(StructuredWarning::export_image_omitted(
                    asset_id.0.clone(),
                    reason,
                ));
        }
    }

    fn register_image(&mut self, asset_id: &AssetId) -> Result<Option<String>, SessionError> {
        if let Some(&idx) = self.image_map.get(asset_id) {
            return Ok(Some(self.images[idx].filename.clone()));
        }
        if self.omitted_assets.contains(asset_id) {
            return Ok(None);
        }
        let Some(asset) = self.work.assets.get(asset_id) else {
            self.record_omitted_asset(asset_id, "asset missing from manuscript");
            return Ok(None);
        };
        let Some((mime, ext)) = canonical_export_image_mime_ext(&asset.mime, &asset.bytes) else {
            self.record_omitted_asset(asset_id, "unsupported or unrecognized image format");
            return Ok(None);
        };
        self.charge_bytes(asset.bytes.len())?;
        let seq = self.images.len() + 1;
        let filename = format!("img-{seq:04}.{ext}");
        let idx = self.images.len();
        self.images.push(MdImageEntry {
            filename: filename.clone(),
            mime,
            bytes: &asset.bytes,
        });
        self.image_map.insert(asset_id.clone(), idx);
        Ok(Some(filename))
    }

    fn emit_nodes(
        &mut self,
        nodes: &[ExportNode<'a>],
        ancestors: &[&'a str],
    ) -> Result<(), SessionError> {
        for node in nodes {
            if !node.children.is_empty() {
                let has_direct_leaf = node.children.iter().any(|c| c.children.is_empty());
                let has_own_blocks = !node.blocks.is_empty();
                let mut next_ancestors = ancestors.to_vec();
                next_ancestors.push(node.title);
                if has_direct_leaf || has_own_blocks {
                    if !ancestors.is_empty() {
                        self.containers_flattened = self.containers_flattened.saturating_add(1);
                    }
                    let joined: Vec<String> = next_ancestors
                        .iter()
                        .map(|t| escape_md_heading_text(t))
                        .filter(|s| !s.is_empty())
                        .collect();
                    let before = self.out.len();
                    if joined.is_empty() {
                        self.out.push_str("#\n\n");
                    } else {
                        let label = joined.join(" / ");
                        let _ = writeln!(self.out, "# {label}\n");
                    }
                    self.check_out_growth(before)?;
                    if has_own_blocks {
                        let resolved = resolve_export_blocks(
                            node.node_id,
                            node.blocks,
                            &self.project.image_overrides,
                            self.include_hidden_images,
                            &mut self.hidden_images_omitted,
                        );
                        for blk in &resolved {
                            self.emit_block(blk, "")?;
                        }
                    }
                    self.emit_nodes(&node.children, &next_ancestors)?;
                } else {
                    self.containers_flattened = self.containers_flattened.saturating_add(1);
                    self.emit_nodes(&node.children, &next_ancestors)?;
                }
            } else {
                // Top-level leaf nodes (e.g. Foreword, Prologue, Epilogue) stay `#` even in a
                // Parts book so re-import does not merge them into a preamble or nest a trailing
                // Epilogue under the previous Part. Only leaves inside a container emit `##`.
                let hashes = if ancestors.is_empty() { "#" } else { "##" };
                let heading = escape_md_heading_text(node.title);
                let kind_marker = match node.kind {
                    NodeKind::FrontMatter => Some("front_matter"),
                    NodeKind::BackMatter => Some("back_matter"),
                    NodeKind::Chapter
                        if !node.title.is_empty()
                            && (classify_node("", node.title, true) != NodeKind::Chapter
                                || classify_node("", node.title, false) != NodeKind::Chapter) =>
                    {
                        Some("chapter")
                    }
                    _ => None,
                };
                let before = self.out.len();
                if heading.is_empty() {
                    let _ = writeln!(self.out, "{hashes}\n");
                } else {
                    let _ = writeln!(self.out, "{hashes} {heading}\n");
                }
                if let Some(marker) = kind_marker {
                    let _ = writeln!(self.out, "<!-- quire:kind={marker} -->\n");
                }
                self.check_out_growth(before)?;
                let resolved = resolve_export_blocks(
                    node.node_id,
                    node.blocks,
                    &self.project.image_overrides,
                    self.include_hidden_images,
                    &mut self.hidden_images_omitted,
                );
                for blk in &resolved {
                    self.emit_block(blk, "")?;
                }
            }
        }
        Ok(())
    }

    fn emit_block(
        &mut self,
        blk: &ExportBlock<'a>,
        quote_prefix: &str,
    ) -> Result<(), SessionError> {
        match blk {
            ExportBlock::Paragraph { content, align } => {
                if align.is_some() {
                    self.alignment_dropped = self.alignment_dropped.saturating_add(1);
                }
                let before = self.out.len();
                let rendered = render_inlines(content, &mut self.footnotes, false);
                for line in rendered.split('\n') {
                    let safe = escape_leading_block_syntax(line);
                    let _ = writeln!(self.out, "{quote_prefix}{safe}");
                }
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
            ExportBlock::Heading {
                level,
                content,
                align,
            } => {
                if align.is_some() {
                    self.alignment_dropped = self.alignment_dropped.saturating_add(1);
                }
                let before = self.out.len();
                let raw_lvl = if self.containerized {
                    usize::from((*level).clamp(2, 6)).saturating_add(1).min(6)
                } else {
                    usize::from((*level).clamp(2, 6))
                };
                let hashes = "#".repeat(raw_lvl);
                let mut rendered =
                    render_inlines(content, &mut self.footnotes, false).replace('\n', " ");
                escape_trailing_atx_hashes(&mut rendered);
                let _ = writeln!(self.out, "{quote_prefix}{hashes} {rendered}");
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
            ExportBlock::Preformatted { content, language } => {
                let before = self.out.len();
                if content
                    .iter()
                    .any(|i| !matches!(i, Inline::Text(_) | Inline::LineBreak))
                {
                    self.preformatted_flattened = self.preformatted_flattened.saturating_add(1);
                }
                let lines = fence_lines(content);
                // The export boundary keeps only hints that pass `model::code_language_hint`,
                // which admits no backtick, so a backtick fence never clashes with its info.
                let fence = code_fence(&lines);
                let info = language.unwrap_or("");
                let _ = writeln!(self.out, "{quote_prefix}{fence}{info}");
                for line in &lines {
                    let _ = writeln!(self.out, "{quote_prefix}{line}");
                }
                let _ = writeln!(self.out, "{quote_prefix}{fence}");
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
            ExportBlock::SceneBreak => {
                let before = self.out.len();
                let _ = writeln!(self.out, "{quote_prefix}---");
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
            ExportBlock::BlockQuote(inner) => {
                let next_prefix = format!("{quote_prefix}> ");
                for child in inner {
                    self.emit_block(child, &next_prefix)?;
                }
                if quote_prefix.is_empty() {
                    let before = self.out.len();
                    self.out.push('\n');
                    self.check_out_growth(before)?;
                }
            }
            ExportBlock::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                if *ordered && list_style.is_some_and(|s| s != OrderedListStyle::Decimal) {
                    self.list_numbering_dropped = self.list_numbering_dropped.saturating_add(1);
                }
                let base_start = start.unwrap_or(1);
                for (idx, item) in items.iter().enumerate() {
                    let before = self.out.len();
                    let rendered = render_inlines(item, &mut self.footnotes, false);
                    let marker = if *ordered {
                        format!("{}. ", base_start.saturating_add(idx as u32))
                    } else {
                        "- ".to_string()
                    };
                    let mut lines = rendered.split('\n');
                    if let Some(first_line) = lines.next() {
                        let safe = escape_leading_block_syntax(first_line);
                        let _ = writeln!(self.out, "{quote_prefix}{marker}{safe}");
                    }
                    for cont in lines {
                        let safe = escape_leading_block_syntax(cont);
                        let _ = writeln!(self.out, "{quote_prefix}  {safe}");
                    }
                    self.check_out_growth(before)?;
                }
                let before = self.out.len();
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
            ExportBlock::Table { headers, rows } => {
                let cols = headers
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0));
                if cols == 0 {
                    return Ok(());
                }
                let (header_row, body_rows): (&[Vec<Inline>], &[Vec<Vec<Inline>>]) =
                    if !headers.is_empty() {
                        (headers, rows)
                    } else if let Some((first, rest)) = rows.split_first() {
                        // GFM pipe tables require a header row before the delimiter line;
                        // promote the first body row instead of fabricating an empty header row.
                        self.table_header_added = self.table_header_added.saturating_add(1);
                        (first.as_slice(), rest)
                    } else {
                        return Ok(());
                    };
                self.emit_table_row(header_row, cols, quote_prefix)?;
                let sep_before = self.out.len();
                self.out.push_str(quote_prefix);
                self.out.push('|');
                for _ in 0..cols {
                    self.out.push_str(" --- |");
                }
                self.out.push('\n');
                self.check_out_growth(sep_before)?;
                for row in body_rows {
                    self.emit_table_row(row, cols, quote_prefix)?;
                }
                let end_before = self.out.len();
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(end_before)?;
            }
            ExportBlock::Image {
                asset_id,
                alt,
                caption,
                ..
            } => {
                if !self.bundle_images {
                    if self.work.assets.get(asset_id).is_some() {
                        self.images_omitted_unbundled =
                            self.images_omitted_unbundled.saturating_add(1);
                    } else {
                        self.record_omitted_asset(asset_id, "asset missing from manuscript");
                    }
                    return Ok(());
                }
                let Some(fname) = self.register_image(asset_id)? else {
                    return Ok(());
                };
                let before = self.out.len();
                let alt_esc = escape_md_bracket_text(alt);
                if let Some(cap) = caption {
                    let cap_esc = escape_md_title(cap);
                    let _ = writeln!(
                        self.out,
                        "{quote_prefix}![{alt_esc}](images/{fname} \"{cap_esc}\")"
                    );
                } else {
                    let _ = writeln!(self.out, "{quote_prefix}![{alt_esc}](images/{fname})");
                }
                let _ = writeln!(self.out, "{quote_prefix}");
                self.check_out_growth(before)?;
            }
        }
        Ok(())
    }

    fn emit_table_row(
        &mut self,
        cells: &'a [Vec<Inline>],
        cols: usize,
        quote_prefix: &str,
    ) -> Result<(), SessionError> {
        let before = self.out.len();
        self.out.push_str(quote_prefix);
        self.out.push('|');
        for col in 0..cols {
            let cell_str = cells
                .get(col)
                .map(|c| render_inlines(c, &mut self.footnotes, true))
                .unwrap_or_default();
            let _ = write!(self.out, " {cell_str} |");
        }
        self.out.push('\n');
        self.check_out_growth(before)
    }
}

/// The text of each line of a preformatted block as a code fence holds it: a fence prints no
/// styling, and footnote text stays out of the code.
fn fence_lines(content: &[Inline]) -> Vec<String> {
    fn push(inline: &Inline, out: &mut String) {
        match inline {
            Inline::Footnote(_) => {}
            Inline::Emphasis(children) | Inline::Strong(children) => {
                children.iter().for_each(|c| push(c, out));
            }
            other => other.plain_text(out),
        }
    }
    split_inline_lines(content)
        .iter()
        .map(|line| {
            let mut text = String::new();
            line.iter().for_each(|i| push(i, &mut text));
            text
        })
        .collect()
}

/// A backtick fence longer than any backtick run inside the block, and at least three long, so
/// no content line can close it.
fn code_fence(lines: &[String]) -> String {
    let mut longest = 0usize;
    for line in lines {
        let mut run = 0usize;
        for ch in line.chars() {
            run = if ch == '`' { run + 1 } else { 0 };
            longest = longest.max(run);
        }
    }
    "`".repeat((longest + 1).max(3))
}

fn has_containers(nodes: &[ExportNode<'_>]) -> bool {
    nodes.iter().any(|n| !n.children.is_empty())
}

fn sanitize_heading_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\n' | '\r') {
            out.push(' ');
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

fn quote_yaml_scalar(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_trailing_atx_hashes(text: &mut String) {
    let trimmed_end = text.trim_end();
    let without_hashes = trimmed_end.trim_end_matches('#');
    if without_hashes.len() < trimmed_end.len()
        && (without_hashes.is_empty()
            || without_hashes.ends_with(' ')
            || without_hashes.ends_with('\t'))
    {
        let insert_at = without_hashes.len();
        text.insert(insert_at, '\\');
    }
}

fn escape_md_heading_text(raw: &str) -> String {
    let clean = sanitize_heading_line(raw);
    let mut escaped = escape_md_text(&clean, false);
    escape_trailing_atx_hashes(&mut escaped);
    // Prevent literal trailing `{#id .class}` in a heading from being stripped as Pandoc attrs on re-import.
    if let Some(open) = escaped.rfind('{')
        && escaped.trim_end().ends_with('}')
    {
        let trailing_bs = escaped[..open]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        if trailing_bs.is_multiple_of(2) {
            escaped.insert(open, '\\');
        }
    }
    escaped
}

fn starts_html_entity(after_amp: &str) -> bool {
    let bytes = after_amp.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if bytes[0] == b'#' {
        if bytes.len() < 3 {
            return false;
        }
        if matches!(bytes[1], b'x' | b'X') {
            let digits = bytes[2..]
                .iter()
                .take_while(|b| b.is_ascii_hexdigit())
                .count();
            return (1..=6).contains(&digits) && bytes.get(2 + digits) == Some(&b';');
        }
        let digits = bytes[1..].iter().take_while(|b| b.is_ascii_digit()).count();
        return (1..=7).contains(&digits) && bytes.get(1 + digits) == Some(&b';');
    }
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    let name_len = bytes
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    (2..=32).contains(&name_len) && bytes.get(name_len) == Some(&b';')
}

fn escape_md_text(raw: &str, in_table: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, ch) in raw.char_indices() {
        if in_table && matches!(ch, '\n' | '\r') {
            out.push(' ');
            continue;
        }
        if ch.is_control() && ch != '\t' {
            continue;
        }
        match ch {
            '\\' | '*' | '_' | '[' | ']' | '<' | '>' | '`' | '~' | '^' => {
                out.push('\\');
                out.push(ch);
            }
            '&' if starts_html_entity(&raw[idx + 1..]) => {
                out.push_str("\\&");
            }
            '|' if in_table => out.push_str("\\|"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_md_html_inline(raw: &str, in_table: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '|' if in_table => out.push_str("\\|"),
            '\n' | '\r' if in_table => out.push(' '),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn escape_leading_block_syntax(line: &str) -> String {
    let stripped = line.trim_start_matches([' ', '\t']);
    let digit_len = stripped.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digit_len) {
        let rest = &stripped[digit_len..];
        if let Some(delim) = rest.as_bytes().first().copied()
            && (delim == b'.' || delim == b')')
            && matches!(rest.as_bytes().get(1), None | Some(b' ' | b'\t'))
        {
            let mut out = String::with_capacity(stripped.len() + 1);
            out.push_str(&stripped[..digit_len]);
            out.push('\\');
            out.push_str(rest);
            return out;
        }
    }
    if stripped.starts_with('#')
        || stripped.starts_with('>')
        || stripped.starts_with("- ")
        || stripped.starts_with("-\t")
        || stripped == "-"
        || stripped.starts_with("+ ")
        || stripped.starts_with("+\t")
        || stripped == "+"
        || stripped.starts_with("---")
        || stripped.starts_with("===")
    {
        format!("\\{stripped}")
    } else {
        stripped.to_string()
    }
}

fn escape_md_bracket_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn escape_md_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders `inlines` as Markdown, collecting their footnotes into `footnotes`.
///
/// Neighbouring italic or bold runs are merged first: written apart, `*a**b*` reads back as
/// `*a*` + stray text, so a Markdown round trip would change the styling.
fn render_inlines(inlines: &[Inline], footnotes: &mut Vec<Vec<Inline>>, in_table: bool) -> String {
    let mut out = String::new();
    let normalized = normalize_inlines(inlines.to_vec());
    render_inlines_into(&mut out, &normalized, Some(footnotes), in_table);
    out
}

/// Writes an italic or bold run as `marker`-wrapped Markdown. Where its markers would touch the
/// markers of another run (`***fluent* adjective**`, `**forgives***me***.**`), Markdown readers do
/// not split them back reliably, so such a run is written with its HTML tag instead
/// (`<strong>*fluent* adjective</strong>`): when it starts or ends with another run, follows a
/// marker, or runs straight into the next italic or bold run.
fn emit_wrapped_emphasis(
    out: &mut String,
    marker: &str,
    tag: &str,
    next: Option<&Inline>,
    children: &[Inline],
    footnotes: Option<&mut Vec<Vec<Inline>>>,
    in_table: bool,
) {
    let mut inner = String::new();
    render_inlines_into(&mut inner, children, footnotes, in_table);
    let trimmed_start = inner.trim_start_matches(char::is_whitespace);
    let lead_len = inner.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches(char::is_whitespace);
    let trail_start = lead_len + trimmed.len();
    if trimmed.is_empty() {
        out.push_str(&inner);
        return;
    }
    out.push_str(&inner[..lead_len]);
    let after_marker = lead_len == 0 && out.ends_with('*');
    let into_run =
        trail_start == inner.len() && matches!(next, Some(Inline::Emphasis(_) | Inline::Strong(_)));
    if trimmed.starts_with('*') || trimmed.ends_with('*') || after_marker || into_run {
        let _ = write!(out, "<{tag}>{trimmed}</{tag}>");
    } else {
        out.push_str(marker);
        out.push_str(trimmed);
        out.push_str(marker);
    }
    out.push_str(&inner[trail_start..]);
}

fn render_inlines_into(
    out: &mut String,
    inlines: &[Inline],
    mut footnotes: Option<&mut Vec<Vec<Inline>>>,
    in_table: bool,
) {
    for (i, inl) in inlines.iter().enumerate() {
        let next = inlines.get(i + 1);
        match inl {
            Inline::Text(s) => out.push_str(&escape_md_text(s, in_table)),
            Inline::Emphasis(children) => {
                emit_wrapped_emphasis(
                    out,
                    "*",
                    "em",
                    next,
                    children,
                    footnotes.as_deref_mut(),
                    in_table,
                );
            }
            Inline::Strong(children) => {
                emit_wrapped_emphasis(
                    out,
                    "**",
                    "strong",
                    next,
                    children,
                    footnotes.as_deref_mut(),
                    in_table,
                );
            }
            Inline::Superscript(s) => {
                out.push_str("<sup>");
                out.push_str(&escape_md_html_inline(s, in_table));
                out.push_str("</sup>");
            }
            Inline::Subscript(s) => {
                out.push_str("<sub>");
                out.push_str(&escape_md_html_inline(s, in_table));
                out.push_str("</sub>");
            }
            Inline::Ruby { base, annotation } => {
                out.push_str("<ruby>");
                out.push_str(&escape_md_html_inline(base, in_table));
                out.push_str("<rt>");
                out.push_str(&escape_md_html_inline(annotation, in_table));
                out.push_str("</rt></ruby>");
            }
            Inline::LineBreak => {
                out.push_str("<br/>");
            }
            Inline::Footnote(children) => {
                if let Some(ref mut fns) = footnotes {
                    fns.push(children.clone());
                    let id = fns.len();
                    let _ = write!(out, "[^{id}]");
                } else {
                    render_inlines_into(out, children, None, in_table);
                }
            }
        }
    }
}

fn build_frontmatter(
    title: &str,
    authors: &[String],
    language: Option<&str>,
    text_direction: Option<&str>,
    page_direction: Option<PageDirection>,
    containerized: bool,
) -> String {
    let mut out = String::from("---\n");
    let _ = writeln!(out, "title: {}", quote_yaml_scalar(title));
    let clean_authors: Vec<&str> = authors
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !clean_authors.is_empty() {
        out.push_str("authors:\n");
        for author in clean_authors {
            let _ = writeln!(out, "  - {}", quote_yaml_scalar(author));
        }
    }
    if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = writeln!(out, "language: {}", quote_yaml_scalar(lang));
    }
    if let Some(dir) = text_direction {
        let _ = writeln!(out, "dir: {dir}");
    }
    if let Some(side) = page_direction {
        let side = match side {
            PageDirection::Ltr => "ltr",
            PageDirection::Rtl => "rtl",
        };
        let _ = writeln!(out, "page-progression-direction: {side}");
    }
    let structure = if containerized { "parts" } else { "flat" };
    let _ = writeln!(out, "quire_structure: {structure}");
    out.push_str("---\n\n");
    out
}

/// Exports a literary project as clean Markdown (`.md` when no bundled images exist, or `.zip`
/// containing `manuscript.md` + `images/*` when images are present and `bundle_images` is `true`).
pub fn export_markdown(
    project: &Project,
    args: &ExportManuscriptArgs,
) -> Result<ManuscriptExportResult, SessionError> {
    export_markdown_with_budget(project, args, MAX_ARCHIVE_TOTAL_BYTES)
}

fn export_markdown_with_budget(
    project: &Project,
    args: &ExportManuscriptArgs,
    max_total_bytes: usize,
) -> Result<ManuscriptExportResult, SessionError> {
    let work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("export_manuscript"))?;
    let selection = resolve_export_selection(project, work, args)?;
    let title = if selection.title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        selection.title
    };
    let lang = work
        .language_for(selection.layout)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let containerized = has_containers(&selection.nodes);
    let is_horizontal_rtl = is_export_horizontal_rtl(work, selection.layout, lang);
    let text_direction = if work.source_writing_mode == Some(SourceWritingMode::VerticalRl) {
        Some("vertical-rl")
    } else if is_horizontal_rtl {
        Some("rtl")
    } else {
        None
    };
    // `dir` says how the text runs, and the binding follows it. A book that is bound on the other
    // side says so with the key that Pandoc reads for EPUB.
    let binding = export_binding(work, selection.layout, is_horizontal_rtl);
    let page_direction = (!binding.follows_text).then_some(binding.side);

    let mut out = String::with_capacity(16 * 1024);
    out.push_str(&build_frontmatter(
        &title,
        &work.metadata.authors,
        lang,
        text_direction,
        page_direction,
        containerized,
    ));
    let mut initial_bytes = 0usize;
    charge_export_bytes(&mut initial_bytes, max_total_bytes, out.len())?;

    let mut ctx = MdBuildCtx {
        work,
        project,
        bundle_images: args.bundle_images,
        include_hidden_images: args.include_hidden_images,
        containerized,
        out,
        footnotes: Vec::new(),
        images: Vec::new(),
        image_map: HashMap::new(),
        total_bytes_budget: initial_bytes,
        max_total_bytes,
        omitted_assets: HashSet::new(),
        omitted_asset_warnings: Vec::new(),
        hidden_images_omitted: 0,
        images_omitted_unbundled: 0,
        containers_flattened: 0,
        preformatted_flattened: 0,
        alignment_dropped: 0,
        list_numbering_dropped: 0,
        table_header_added: 0,
    };

    ctx.emit_nodes(&selection.nodes, &[])?;

    if !ctx.footnotes.is_empty() {
        for idx in 0..ctx.footnotes.len() {
            let n = idx + 1;
            let mut note_str = String::new();
            render_inlines_into(&mut note_str, &ctx.footnotes[idx], None, false);
            let single_line = note_str.replace('\n', " ");
            let safe = escape_leading_block_syntax(&single_line);
            let before = ctx.out.len();
            let _ = writeln!(ctx.out, "[^{n}]: {safe}");
            ctx.check_out_growth(before)?;
        }
    }

    let mut structured_warnings = Vec::new();
    if ctx.hidden_images_omitted > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportHiddenImagesOmitted {
                count: ctx.hidden_images_omitted,
            },
        ));
    }
    if ctx.alignment_dropped > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownAlignmentDropped {
                count: ctx.alignment_dropped,
            },
        ));
    }
    if ctx.list_numbering_dropped > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownListNumberingDropped {
                count: ctx.list_numbering_dropped,
            },
        ));
    }
    if ctx.table_header_added > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownTableHeaderAdded {
                count: ctx.table_header_added,
            },
        ));
    }
    if ctx.preformatted_flattened > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownPreformattedFlattened {
                count: ctx.preformatted_flattened,
            },
        ));
    }
    if ctx.containers_flattened > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownContainersFlattened {
                count: ctx.containers_flattened,
            },
        ));
    }
    if ctx.images_omitted_unbundled > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportMarkdownImagesOmitted {
                count: ctx.images_omitted_unbundled,
            },
        ));
    }
    structured_warnings.extend(ctx.omitted_asset_warnings);
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    if ctx.images.is_empty() {
        let bytes = ctx.out.into_bytes();
        if bytes.len() > max_total_bytes {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            });
        }
        Ok(ManuscriptExportResult {
            format: ExportManuscriptFormat::Markdown,
            bytes,
            filename_ext: "md".to_string(),
            mime_type: "text/markdown; charset=utf-8".to_string(),
            hidden_images_omitted: ctx.hidden_images_omitted,
            warnings,
            structured_warnings,
        })
    } else {
        let mut zip = BoundedZipWriter::with_limit(max_total_bytes);
        zip.write_deflated("manuscript.md", ctx.out.as_bytes())?;
        for img in &ctx.images {
            let path = format!("images/{}", img.filename);
            if is_already_compressed_mime(img.mime) {
                zip.write_stored(&path, img.bytes)?;
            } else {
                zip.write_deflated(&path, img.bytes)?;
            }
        }
        let bytes = zip.finish()?;
        Ok(ManuscriptExportResult {
            format: ExportManuscriptFormat::Markdown,
            bytes,
            filename_ext: "zip".to_string(),
            mime_type: "application/zip".to_string(),
            hidden_images_omitted: ctx.hidden_images_omitted,
            warnings,
            structured_warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::WarningDetail;
    use crate::importer::Importer;
    use crate::importer::markdown::MarkdownImporter;
    use crate::model::{Block, LiteraryNode, NodeId, NodeKind};

    fn preformatted_of(work: &Work) -> Vec<(Vec<String>, Option<String>)> {
        fn walk(blocks: &[Block], out: &mut Vec<(Vec<String>, Option<String>)>) {
            for b in blocks {
                match b {
                    Block::Preformatted { content, language } => {
                        out.push((crate::model::plain_lines(content), language.clone()));
                    }
                    Block::BlockQuote(inner) => walk(inner, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for node in &work.tree {
            walk(&node.blocks, &mut out);
        }
        out
    }

    #[test]
    fn fenced_code_round_trips_through_preformatted_and_markdown_export() {
        const PIECES: &[&str] = &[
            "let x = 1;",
            "`tick`",
            "``double``",
            "```",
            "````inner````",
            "~~~",
            "# not a heading",
            "> not a quote",
            "- not a list",
            "<b>raw</b> &amp; [^1]",
            "a  b   c",
            "trailing  ",
            "\tx",
            "*not em*",
        ];
        const INFOS: &[&str] = &["", "rust", "c++", "objective-c {.numberLines}", "py3"];
        crate::testkit::run_seeded("markdown_code_round_trip", 120, |case, rng| {
            let line_count = 1 + rng.range(6);
            let mut lines: Vec<String> = Vec::new();
            for li in 0..line_count {
                if li > 0 && li + 1 < line_count && rng.bool_pct(20) {
                    lines.push(String::new());
                    continue;
                }
                let indent = " ".repeat(rng.range(9));
                let tab = if rng.bool_pct(15) { "\t" } else { "" };
                let piece = rng.choose(PIECES);
                lines.push(format!("{tab}{indent}{piece}"));
            }
            let info = *rng.choose(INFOS);
            let quoted = rng.bool_pct(33);
            let fence_len = lines
                .iter()
                .flat_map(|l| l.split(|c| c != '`'))
                .map(str::len)
                .max()
                .unwrap_or(0)
                .max(2)
                + 1;
            let fence = "`".repeat(fence_len);
            let prefix = if quoted { "> " } else { "" };
            let mut md = String::from("# Chapter\n\nBefore.\n\n");
            md.push_str(&format!("{prefix}{fence}{info}\n"));
            for l in &lines {
                md.push_str(&format!("{prefix}{l}\n"));
            }
            md.push_str(&format!("{prefix}{fence}\n\nAfter.\n"));

            let first = MarkdownImporter.import(md.as_bytes()).expect("import");
            let expected_lines: Vec<String> = lines
                .iter()
                .map(|l| crate::model::expand_tabs(l).into_owned())
                .collect();
            let expected_lang = crate::model::code_language_hint(info);
            let got = preformatted_of(&first);
            assert_eq!(
                got,
                vec![(expected_lines, expected_lang)],
                "case {case} source:\n{md}"
            );
            assert!(
                !first.structured_import_warnings.iter().any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::MarkdownCodeBlocksFlattened { .. })
                )),
                "case {case}"
            );

            let exported = export_markdown(
                &Project::from_work(first.clone()),
                &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
            )
            .expect("export markdown");
            let again = MarkdownImporter.import(&exported.bytes).expect("reimport");
            assert_eq!(
                preformatted_of(&again),
                got,
                "case {case} exported:\n{}",
                String::from_utf8_lossy(&exported.bytes)
            );
        });
    }

    /// A code fence holds plain text: preformatted lines export with their visible text only, a
    /// footnote's text never lands inside the fence, and the export counts every preformatted
    /// block that lost styling or footnotes in one warning (none when nothing was lost).
    #[test]
    fn preformatted_styling_and_footnotes_never_leak_into_fences_and_are_counted() {
        crate::testkit::run_seeded("markdown_preformatted_flattened", 120, |case, rng| {
            let mut blocks = Vec::new();
            let mut expected_lines = Vec::new();
            let mut lossy = 0usize;
            for _ in 0..1 + rng.range(4) {
                let mut content = Vec::new();
                let mut lines = Vec::new();
                let mut lost = false;
                for li in 0..1 + rng.range(4) {
                    if li > 0 {
                        content.push(Inline::LineBreak);
                    }
                    let word = format!("code{li}");
                    let piece = match rng.range(6) {
                        0 => Inline::Emphasis(vec![Inline::Text(word.clone())]),
                        1 => Inline::Strong(vec![Inline::Text(word.clone())]),
                        2 => Inline::Superscript(word.clone()),
                        _ => Inline::Text(word.clone()),
                    };
                    lost |= !matches!(piece, Inline::Text(_));
                    content.push(Inline::Text("  ".into()));
                    content.push(piece);
                    if rng.bool_pct(30) {
                        content.push(Inline::Footnote(vec![Inline::Text("NOTEWORD".into())]));
                        lost = true;
                    }
                    lines.push(format!("  {word}"));
                }
                lossy += usize::from(lost);
                expected_lines.push((lines, None));
                let block = Block::Preformatted {
                    content,
                    language: None,
                };
                blocks.push(if rng.bool_pct(30) {
                    Block::BlockQuote(vec![block])
                } else {
                    block
                });
            }
            let mut work = Work::default();
            work.tree.push(LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Code".into(),
                blocks,
                children: Vec::new(),
            });
            let exported = export_markdown(
                &Project::from_work(work),
                &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
            )
            .expect("export markdown");
            let md = String::from_utf8_lossy(&exported.bytes).into_owned();
            assert!(
                !md.contains("NOTEWORD") && !md.contains("[^"),
                "case {case}:\n{md}"
            );
            let again = MarkdownImporter.import(md.as_bytes()).expect("reimport");
            assert_eq!(
                preformatted_of(&again),
                expected_lines,
                "case {case}:\n{md}"
            );
            let counted: Vec<usize> = exported
                .structured_warnings
                .iter()
                .filter_map(|w| match w.detail {
                    Some(WarningDetail::ExportMarkdownPreformattedFlattened { count }) => {
                        Some(count)
                    }
                    _ => None,
                })
                .collect();
            let expected: Vec<usize> = (lossy > 0).then_some(lossy).into_iter().collect();
            assert_eq!(counted, expected, "case {case}:\n{md}");
        });
    }

    #[test]
    fn markdown_preserves_container_own_prose_and_warns_missing_images() {
        let mut work = Work::default();
        work.metadata.title = "Epigraph Volume".into();
        let ch = LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "Chapter One".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Chapter prose.".into())]),
                Block::Image {
                    asset_id: AssetId("missing-md-img".into()),
                    alt: "Missing".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        };
        let part = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Opening epigraph for Part I.".into(),
            )])],
            children: vec![ch],
        };
        work.tree.push(part);
        work.next_node_id = Some(3);

        let project = Project::from_work(work);
        let exported = export_markdown(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");

        let md = String::from_utf8(exported.bytes).expect("utf8 md");
        let part_pos = md.find("# Part I").expect("part heading");
        let epigraph_pos = md
            .find("Opening epigraph for Part I.")
            .expect("part epigraph");
        let ch_pos = md.find("## Chapter One").expect("chapter heading");
        assert!(
            part_pos < epigraph_pos && epigraph_pos < ch_pos,
            "container prose must appear between container heading and child chapter:\n{md}"
        );
        assert!(exported.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "missing-md-img"
        )));
    }

    #[test]
    fn markdown_escapes_titles_emphasis_whitespace_block_markers_entities_and_table_html() {
        let mut work = Work::default();
        work.metadata.title = "Escaping Edge Cases".into();
        let ch = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "*Notes* & <img src=\"x\"> #".into(),
            blocks: vec![
                Block::paragraph(vec![
                    Inline::Emphasis(vec![Inline::Text("word ".into())]),
                    Inline::Strong(vec![Inline::Text(" bold ".into())]),
                    Inline::Text("tail".into()),
                ]),
                Block::paragraph(vec![Inline::Text("1984. It was a bright cold day.".into())]),
                Block::paragraph(vec![Inline::Text(
                    "\t    Indented prose stays a paragraph.".into(),
                )]),
                Block::paragraph(vec![Inline::Text(
                    "Entities &amp; &#38; and Tom & Jerry.".into(),
                )]),
                Block::Table {
                    headers: vec![
                        vec![Inline::Text("Formula".into())],
                        vec![Inline::Text("Ruby".into())],
                    ],
                    rows: vec![vec![
                        vec![
                            Inline::Superscript("a|b\nc".into()),
                            Inline::Subscript("x|y".into()),
                        ],
                        vec![Inline::Ruby {
                            base: "漢|字".into(),
                            annotation: "か|ん\nじ".into(),
                        }],
                    ]],
                },
            ],
            children: Vec::new(),
        };
        work.tree.push(ch);
        work.next_node_id = Some(2);

        let project = Project::from_work(work);
        let exported = export_markdown(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        let md = String::from_utf8(exported.bytes.clone()).expect("utf8 md");

        assert!(
            md.contains("# \\*Notes\\* & \\<img src=\"x\"\\> \\#"),
            "title should escape emphasis, html, and trailing hashes:\n{md}"
        );
        assert!(
            md.contains("*word*  **bold** tail"),
            "emphasis whitespace must be hoisted outside delimiters:\n{md}"
        );
        assert!(
            md.contains("\n1984\\. It was a bright cold day.\n"),
            "ordered list marker must be escaped:\n{md}"
        );
        assert!(
            md.contains("\nIndented prose stays a paragraph.\n"),
            "leading tabs/spaces must not emit an indented code block:\n{md}"
        );
        assert!(
            md.contains("Entities \\&amp; \\&#38; and Tom & Jerry."),
            "entity-like ampersands must be escaped while plain & stays clean:\n{md}"
        );
        assert!(
            md.contains(
                "| <sup>a\\|b c</sup><sub>x\\|y</sub> | <ruby>漢\\|字<rt>か\\|ん じ</rt></ruby> |"
            ),
            "table HTML inlines must escape pipes and newlines:\n{md}"
        );

        // Verify clean round-trip through MarkdownImporter.
        let reimported = MarkdownImporter
            .import(&exported.bytes)
            .expect("reimport markdown");
        assert_eq!(reimported.tree.len(), 1);
        assert_eq!(reimported.tree[0].title, "*Notes* & <img src=\"x\"> #");
        assert_eq!(
            reimported.tree[0].blocks[1],
            Block::paragraph(vec![Inline::Text("1984. It was a bright cold day.".into())])
        );
        assert_eq!(
            reimported.tree[0].blocks[3],
            Block::paragraph(vec![Inline::Text(
                "Entities &amp; &#38; and Tom & Jerry.".into()
            )])
        );
        assert_eq!(
            reimported.tree[0].blocks[4],
            Block::Table {
                headers: vec![
                    vec![Inline::Text("Formula".into())],
                    vec![Inline::Text("Ruby".into())],
                ],
                rows: vec![vec![
                    vec![
                        Inline::Superscript("a|b c".into()),
                        Inline::Subscript("x|y".into()),
                    ],
                    vec![Inline::Ruby {
                        base: "漢|字".into(),
                        annotation: "か|ん じ".into(),
                    }],
                ]],
            }
        );
    }

    #[test]
    fn markdown_escapes_leading_block_syntax_in_list_items_and_footnotes() {
        let mut work = Work::default();
        work.metadata.title = "List & Footnote Escaping".into();
        let ch = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter One".into(),
            blocks: vec![
                Block::list(
                    false,
                    vec![
                        vec![Inline::Text("# Heading-like item".into())],
                        vec![Inline::Text("1. Ordered-like item".into())],
                        vec![Inline::Text("- Bullet-like item".into())],
                        vec![Inline::Text("> Quote-like item".into())],
                    ],
                ),
                Block::list(
                    true,
                    vec![
                        vec![Inline::Text("# Second heading-like".into())],
                        vec![Inline::Text("- Second bullet-like".into())],
                    ],
                ),
                Block::paragraph(vec![
                    Inline::Text("Notes:".into()),
                    Inline::Footnote(vec![Inline::Text("# Heading note".into())]),
                    Inline::Text(" ".into()),
                    Inline::Footnote(vec![Inline::Text("1. Numbered note".into())]),
                    Inline::Text(" ".into()),
                    Inline::Footnote(vec![Inline::Text("- Dashed note".into())]),
                    Inline::Text(" ".into()),
                    Inline::Footnote(vec![Inline::Text("> Quoted note".into())]),
                ]),
            ],
            children: Vec::new(),
        };
        work.tree.push(ch);
        work.next_node_id = Some(2);

        let exported = export_markdown(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        let md = String::from_utf8(exported.bytes.clone()).expect("utf8 md");

        assert!(md.contains("- \\# Heading-like item"), "md:\n{md}");
        assert!(md.contains("- 1\\. Ordered-like item"), "md:\n{md}");
        assert!(md.contains("- \\- Bullet-like item"), "md:\n{md}");
        assert!(md.contains("- \\> Quote-like item"), "md:\n{md}");
        assert!(md.contains("[^1]: \\# Heading note"), "md:\n{md}");
        assert!(md.contains("[^2]: 1\\. Numbered note"), "md:\n{md}");
        assert!(md.contains("[^3]: \\- Dashed note"), "md:\n{md}");
        assert!(md.contains("[^4]: \\> Quoted note"), "md:\n{md}");

        // Re-import through MarkdownImporter to verify zero nested headings/lists/quotes appear.
        let reimported = MarkdownImporter
            .import(&exported.bytes)
            .expect("reimport markdown");
        assert_eq!(reimported.tree.len(), 1);
        assert_eq!(
            reimported.tree[0].blocks[0],
            Block::list(
                false,
                vec![
                    vec![Inline::Text("# Heading-like item".into())],
                    vec![Inline::Text("1. Ordered-like item".into())],
                    vec![Inline::Text("- Bullet-like item".into())],
                    vec![Inline::Text("> Quote-like item".into())],
                ],
            )
        );
        assert_eq!(
            reimported.tree[0].blocks[1],
            Block::list(
                true,
                vec![
                    vec![Inline::Text("# Second heading-like".into())],
                    vec![Inline::Text("- Second bullet-like".into())],
                ],
            )
        );
        let Block::Paragraph { content, .. } = &reimported.tree[0].blocks[2] else {
            panic!(
                "expected footnote paragraph: {:?}",
                reimported.tree[0].blocks
            );
        };
        let notes: Vec<String> = content
            .iter()
            .filter_map(|inl| match inl {
                Inline::Footnote(inner) => Some(crate::export::inlines_plain_text(inner)),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes,
            vec![
                "# Heading note",
                "1. Numbered note",
                "- Dashed note",
                "> Quoted note",
            ]
        );
    }

    #[test]
    fn markdown_roundtrip_preserves_html_entities_part_prose_flat_subheadings_and_image_zip() {
        use crate::importer::ImporterRegistry;
        use crate::model::AssetStore;

        // 1. `<sup>` and `<ruby>` containing `&` and `<`, plus literal `&amp;` and `—`.
        let mut ent_work = Work::default();
        ent_work.metadata.title = "Entity Roundtrip".into();
        ent_work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Text("Tom ".into()),
                Inline::Superscript("a&b".into()),
                Inline::Text(" plus ".into()),
                Inline::Ruby {
                    base: "X&Y".into(),
                    annotation: "p<q".into(),
                },
                Inline::Text(" — \u{201C}quoted\u{201D} literal &amp; end.".into()),
            ])],
            children: Vec::new(),
        });
        let ent_exp = export_markdown(
            &Project::from_work(ent_work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export entity markdown");
        let ent_re = MarkdownImporter
            .import(&ent_exp.bytes)
            .expect("reimport entity markdown");
        let Block::Paragraph { ref content, .. } = ent_re.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            ent_re.tree[0].blocks[0].plain_text(),
            "Tom a&b plus X&Y — \u{201C}quoted\u{201D} literal &amp; end."
        );
        assert!(content.contains(&Inline::Superscript("a&b".into())));
        assert!(content.contains(&Inline::Ruby {
            base: "X&Y".into(),
            annotation: "p<q".into(),
        }));

        // 2. Scenario A: Parts WITH intro prose + child chapters round-trip identically.
        let mut parts_work = Work::default();
        parts_work.metadata.title = "Parts With Intro".into();
        parts_work.tree = vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Intro prose for part 1 PARTPROSE1.".into(),
                )])],
                children: vec![
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1.1".into(),
                        blocks: vec![
                            Block::paragraph(vec![Inline::Text("Body 1.1.".into())]),
                            Block::heading(2, vec![Inline::Text("Inner Sub".into())]),
                        ],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(3),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1.2".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("Body 1.2.".into())])],
                        children: Vec::new(),
                    },
                ],
            },
            LiteraryNode {
                id: NodeId(4),
                kind: NodeKind::Part,
                title: "Part 2".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Intro prose for part 2 PARTPROSE2.".into(),
                )])],
                children: vec![LiteraryNode {
                    id: NodeId(5),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2.1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Body 2.1.".into())])],
                    children: Vec::new(),
                }],
            },
        ];
        let parts_exp = export_markdown(
            &Project::from_work(parts_work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export parts markdown");
        let parts_re = MarkdownImporter
            .import(&parts_exp.bytes)
            .expect("reimport parts markdown");
        assert_eq!(parts_re.tree.len(), 2);
        assert_eq!(parts_re.tree[0].kind, NodeKind::Part);
        assert_eq!(parts_re.tree[0].title, "Part 1");
        assert_eq!(
            parts_re.tree[0].blocks[0].plain_text(),
            "Intro prose for part 1 PARTPROSE1."
        );
        assert_eq!(parts_re.tree[0].children.len(), 2);
        assert_eq!(parts_re.tree[0].children[0].kind, NodeKind::Chapter);
        assert_eq!(parts_re.tree[0].children[0].title, "Chapter 1.1");
        assert!(matches!(
            parts_re.tree[0].children[0].blocks[1],
            Block::Heading { level: 2, .. }
        ));
        assert_eq!(parts_re.tree[1].kind, NodeKind::Part);
        assert_eq!(
            parts_re.tree[1].blocks[0].plain_text(),
            "Intro prose for part 2 PARTPROSE2."
        );
        assert_eq!(parts_re.tree[1].children.len(), 1);

        // 3. Scenario B: Flat chapter opening directly with a `## Notes` subheading stays flat.
        let mut flat_work = Work::default();
        flat_work.metadata.title = "Flat Chapter With Heading".into();
        flat_work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::heading(2, vec![Inline::Text("Notes".into())]),
                Block::paragraph(vec![Inline::Text("Walk north.".into())]),
            ],
            children: Vec::new(),
        });
        let flat_exp = export_markdown(
            &Project::from_work(flat_work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export flat markdown");
        let flat_re = MarkdownImporter
            .import(&flat_exp.bytes)
            .expect("reimport flat markdown");
        assert_eq!(flat_re.tree.len(), 1);
        assert_eq!(flat_re.tree[0].kind, NodeKind::Chapter);
        assert_eq!(flat_re.tree[0].title, "Chapter 1");
        assert!(flat_re.tree[0].children.is_empty());
        assert!(matches!(
            flat_re.tree[0].blocks[0],
            Block::Heading { level: 2, .. }
        ));

        // 4. Markdown export with bundled images (`.zip`) re-imports via ImporterRegistry
        // preserving both prose and embedded images.
        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d,
            0xb0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let mut assets = AssetStore::default();
        let aid = assets.insert("plates/crest.png", "image/png", PNG_1X1.to_vec());
        let mut ill_work = Work {
            metadata: crate::model::WorkMetadata {
                title: "Illustrated Bundle".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Opening text.".into())]),
                    Block::Image {
                        asset_id: aid,
                        alt: "Crest".into(),
                        caption: Some("Fig. 1".into()),
                    },
                ],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        ill_work.next_node_id = Some(2);
        let zip_exp = export_markdown(
            &Project::from_work(ill_work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export illustrated markdown zip");
        assert_eq!(zip_exp.filename_ext, "zip");

        let reg = ImporterRegistry::new().with_builtin_text_importers();
        let mut session = crate::session::QuireSession::new();
        let report = session
            .import_with_registry(&reg, Some("illustrated.zip"), zip_exp.bytes)
            .expect("re-import Markdown+images ZIP bundle");
        assert_eq!(report.chapter_count, 1);
        assert_eq!(report.asset_count, 1);
        let re_work = session.project().unwrap().work().unwrap();
        assert_eq!(re_work.tree[0].blocks[0].plain_text(), "Opening text.");
        assert!(matches!(
            &re_work.tree[0].blocks[1],
            Block::Image { alt, caption, .. } if alt == "Crest" && caption.as_deref() == Some("Fig. 1")
        ));
    }

    #[test]
    fn markdown_roundtrip_preserves_mixed_toplevel_leaves_with_parts_and_direction() {
        use crate::importer::{Importer, MarkdownImporter};

        let src = "---\ntitle: Parts Book\nlanguage: ja\ndir: vertical-rl\nquire_structure: parts\n---\n\n# Foreword\n\nForeword prose.\n\n### Subheading\n\nMore foreword.\n\n# Prologue\n\nPrologue prose.\n\n# Part One\n\n## Chapter 1\n\nBody 1.\n\n# Part Two\n\n## Chapter 2\n\nBody 2.\n\n# Epilogue\n\nEpilogue prose.\n";
        let work = MarkdownImporter.import(src.as_bytes()).expect("import src");
        assert_eq!(work.source_page_direction, Some(PageDirection::Rtl));
        assert_eq!(
            work.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );

        let proj = Project::from_work(work.clone());
        assert_eq!(proj.volumes[0].layout.page_direction, PageDirection::Rtl);

        let exported = export_markdown(
            &proj,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        let md_str = std::str::from_utf8(&exported.bytes).expect("utf-8");
        assert!(
            md_str.contains("dir: vertical-rl\n"),
            "exported frontmatter must preserve vertical-rl direction:\n{md_str}"
        );
        assert!(
            md_str.contains("# Foreword\n"),
            "Foreword must be H1:\n{md_str}"
        );
        assert!(
            md_str.contains("# Prologue\n"),
            "Prologue must be H1:\n{md_str}"
        );
        assert!(
            md_str.contains("# Epilogue\n"),
            "Epilogue must be H1:\n{md_str}"
        );
        assert!(
            md_str.contains("## Chapter 1\n"),
            "Chapter 1 must be H2:\n{md_str}"
        );

        let reimported = MarkdownImporter
            .import(&exported.bytes)
            .expect("reimport markdown");
        type NodeSummary = (NodeKind, String, Vec<(NodeKind, String)>);
        let summary = |nodes: &[LiteraryNode]| -> Vec<NodeSummary> {
            nodes
                .iter()
                .map(|n| {
                    (
                        n.kind,
                        n.title.clone(),
                        n.children
                            .iter()
                            .map(|c| (c.kind, c.title.clone()))
                            .collect(),
                    )
                })
                .collect()
        };
        assert_eq!(summary(&work.tree), summary(&reimported.tree));
        assert_eq!(reimported.source_page_direction, Some(PageDirection::Rtl));
        assert_eq!(
            reimported.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );
    }

    /// A book can be bound on the right and read left-to-right, as a translated manga does, or be
    /// bound on the left and set in vertical lines.
    #[test]
    fn markdown_keeps_the_binding_apart_from_how_the_text_runs() {
        const BOUND_LEFT: &str = "page-progression-direction: ltr";
        const BOUND_RIGHT: &str = "page-progression-direction: rtl";
        let cases: [(_, _, _, &[&str]); 6] = [
            ("en", PageDirection::Ltr, None, &[]),
            (
                "en",
                PageDirection::Rtl,
                Some(SourceWritingMode::HorizontalLtr),
                &[BOUND_RIGHT],
            ),
            ("ja", PageDirection::Rtl, None, &[BOUND_RIGHT]),
            (
                "ja",
                PageDirection::Rtl,
                Some(SourceWritingMode::VerticalRl),
                &["dir: vertical-rl"],
            ),
            (
                "ja",
                PageDirection::Ltr,
                Some(SourceWritingMode::VerticalRl),
                &["dir: vertical-rl", BOUND_LEFT],
            ),
            (
                "ar",
                PageDirection::Rtl,
                Some(SourceWritingMode::HorizontalRtl),
                &["dir: rtl"],
            ),
        ];
        for (language, binding, writing_mode, lines) in cases {
            let mut work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "One".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
                    children: Vec::new(),
                }],
                source_page_direction: Some(binding),
                source_writing_mode: writing_mode,
                next_node_id: Some(2),
                ..Work::default()
            };
            work.metadata.title = "Bound".into();
            work.metadata.language = Some(language.into());

            // The side comes from the file that the book came from, or from its layout. A layout on
            // the left is also where a book starts, so there only the file can bind vertical text.
            let mut projects = vec![Project::from_work(work.clone())];
            if !lines.contains(&BOUND_LEFT) {
                let mut by_layout = Project::from_work(Work {
                    source_page_direction: None,
                    ..work.clone()
                });
                by_layout.volumes[0].layout.page_direction = binding;
                projects.push(by_layout);
            }
            for project in projects {
                let exported = export_markdown(
                    &project,
                    &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
                )
                .expect("export markdown");
                let text = std::str::from_utf8(&exported.bytes).expect("utf-8");
                let found: Vec<&str> = text
                    .lines()
                    .filter(|l| l.starts_with("dir:") || l.starts_with("page-progression"))
                    .collect();
                assert_eq!(found, lines, "{language} {binding:?}");
                let reimported = MarkdownImporter.import(&exported.bytes).expect("reimport");
                crate::testkit::book_diff::assert_same_book(&work, &reimported);
            }
        }
    }

    #[test]
    fn markdown_roundtrip_preserves_explicit_front_back_and_chapter_kinds() {
        use crate::importer::{Importer, MarkdownImporter};

        let src = "---\ntitle: Kinds\nquire_structure: parts\n---\n\n# Note to the Reader\n\nFront prose.\n\n# Part I\n\n## Chapter 1\n\nBody 1.\n\n## Preface\n\nActually a chapter.\n\n# Sources\n\nBack prose.\n";
        let mut work = MarkdownImporter.import(src.as_bytes()).expect("import src");
        work.tree[0].kind = NodeKind::FrontMatter;
        work.tree[1].children[1].kind = NodeKind::Chapter;
        work.tree[2].kind = NodeKind::BackMatter;

        let proj = Project::from_work(work.clone());
        let exported = export_markdown(
            &proj,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        let md_str = std::str::from_utf8(&exported.bytes).expect("utf-8");
        assert!(md_str.contains("<!-- quire:kind=front_matter -->"));
        assert!(md_str.contains("<!-- quire:kind=back_matter -->"));
        assert!(md_str.contains("<!-- quire:kind=chapter -->"));

        // Unknown comments must be ignored cleanly without leaking prose or overriding kinds.
        let with_unknown = format!("{md_str}\n<!-- editorial note -->\n");
        let reimported = MarkdownImporter
            .import(with_unknown.as_bytes())
            .expect("reimport markdown");
        assert_eq!(reimported.tree[0].kind, NodeKind::FrontMatter);
        assert_eq!(reimported.tree[0].title, "Note to the Reader");
        assert_eq!(reimported.tree[1].kind, NodeKind::Part);
        assert_eq!(reimported.tree[1].children[0].kind, NodeKind::Chapter);
        assert_eq!(reimported.tree[1].children[1].kind, NodeKind::Chapter);
        assert_eq!(reimported.tree[1].children[1].title, "Preface");
        assert_eq!(reimported.tree[2].kind, NodeKind::BackMatter);
        assert_eq!(reimported.tree[2].title, "Sources");
    }

    #[test]
    fn markdown_export_headerless_table_does_not_fabricate_empty_header_row() {
        use crate::importer::{Importer, MarkdownImporter};

        let mut work = Work::default();
        work.metadata.title = "Tables".into();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Data".into(),
            blocks: vec![Block::Table {
                headers: Vec::new(),
                rows: vec![
                    vec![
                        vec![Inline::Text("Alpha".into())],
                        vec![Inline::Text("Beta".into())],
                    ],
                    vec![
                        vec![Inline::Text("Gamma".into())],
                        vec![Inline::Text("Delta".into())],
                    ],
                ],
            }],
            children: Vec::new(),
        });
        let project = Project::from_work(work);
        let exported = export_markdown(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        let md = String::from_utf8(exported.bytes.clone()).expect("utf8");
        assert!(
            !md.contains("|  |"),
            "headerless table must not fabricate an empty header row:\n{md}"
        );
        assert!(
            md.contains("| Alpha | Beta |\n| --- | --- |\n| Gamma | Delta |"),
            "expected clean GFM table without synthetic empty header:\n{md}"
        );

        let reimported = MarkdownImporter
            .import(&exported.bytes)
            .expect("reimport markdown");
        assert_eq!(
            reimported.tree[0].blocks[0],
            Block::Table {
                headers: vec![
                    vec![Inline::Text("Alpha".into())],
                    vec![Inline::Text("Beta".into())],
                ],
                rows: vec![vec![
                    vec![Inline::Text("Gamma".into())],
                    vec![Inline::Text("Delta".into())],
                ]],
            }
        );
        // The promoted header is a loss, so the export says so.
        assert!(exported.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ExportMarkdownTableHeaderAdded { count: 1 })
        )));
    }
}
