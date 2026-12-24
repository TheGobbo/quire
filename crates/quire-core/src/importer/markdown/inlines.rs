use std::collections::HashMap;

use crate::images::{MAX_IMAGE_ASSET_BYTES, manuscript_image};
use crate::importer::budget::{
    count_inline_bytes, count_inline_nodes, count_inline_words, short_path,
};
use crate::importer::postprocess::{collapse_inline_ws, normalize_inlines};
use crate::importer::zip_io::{
    decode_data_image_uri, guess_mime, mime_to_ext, percent_decode, read_zip_into,
};
use crate::importer::{ImportContext, ImportError};
use crate::model::{Block, Inline};
use crate::warning_classify::{StructuredWarning, WarningDetail};

use super::blocks::is_pandoc_attr_list;
use super::{CachedFootnote, MAX_HTML_TAG_NAME_BYTES, MAX_INLINE_DEPTH, MdParseState};

impl<'a> MdParseState<'a> {
    pub(super) fn parse_paragraph_lines(
        &mut self,
        lines: &[&str],
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<Inline>, ImportError> {
        // Join consecutive physical lines into one paragraph string before inline parsing so
        // spans (`*em*`, `**strong**`, `[link](url)`, `` `code` ``) work across soft wraps.
        // Because top-level input was split on `\n`, `\n` inside `joined` uniquely marks an
        // explicit CommonMark hard line break (two trailing spaces or unescaped trailing `\`).
        let mut joined = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
        let mut pending_sep: Option<char> = None;
        for (idx, &raw_line) in lines.iter().enumerate() {
            let is_last = idx + 1 == lines.len();
            let (content, hard_break) = if !is_last {
                if let Some(stripped) = raw_line.strip_suffix('\\') {
                    // Only a hard break if not an escaped backslash (`\\`).
                    let trailing_slashes =
                        stripped.bytes().rev().take_while(|&b| b == b'\\').count();
                    if trailing_slashes.is_multiple_of(2) {
                        (stripped.trim(), true)
                    } else {
                        (raw_line.trim(), false)
                    }
                } else if raw_line.ends_with("  ") {
                    (raw_line.trim(), true)
                } else {
                    (raw_line.trim(), false)
                }
            } else {
                (raw_line.trim(), false)
            };

            if !content.is_empty() {
                if let Some(sep) = pending_sep.take() {
                    joined.push(sep);
                }
                joined.push_str(content);
            }
            if !is_last && !joined.is_empty() && pending_sep != Some('\n') {
                pending_sep = Some(if hard_break { '\n' } else { ' ' });
            }
        }
        if joined.is_empty() {
            return Ok(Vec::new());
        }
        let all_inlines = self.parse_inlines(&joined, 0, pending_imgs, ctx)?;
        Ok(normalize_inlines(all_inlines))
    }

    pub(super) fn parse_inlines(
        &mut self,
        input: &str,
        depth: usize,
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<Inline>, ImportError> {
        if depth >= MAX_INLINE_DEPTH {
            let cleaned = collapse_inline_ws(input);
            if cleaned.is_empty() {
                return Ok(Vec::new());
            }
            ctx.content_budget.add_inlines(1)?;
            ctx.content_budget.add_text_words(&cleaned)?;
            return Ok(vec![Inline::Text(cleaned)]);
        }

        let mut out: Vec<Inline> = Vec::new();
        let bytes = input.as_bytes();
        let mut memo = InlineScanMemo::new(bytes.len());
        let mut i = 0usize;
        let mut text_start = 0usize;

        let flush_plain = |out: &mut Vec<Inline>,
                           src: &str,
                           start: usize,
                           end: usize,
                           ctx: &mut ImportContext<'_>|
         -> Result<(), ImportError> {
            if start < end {
                let slice = &src[start..end];
                let cleaned = collapse_inline_ws(slice);
                if !cleaned.is_empty() {
                    push_text(out, &cleaned, ctx)?;
                }
            }
            Ok(())
        };

        while i < bytes.len() {
            memo.charge_steps(1, ctx)?;
            let b = bytes[i];
            match b {
                // Explicit hard line break injected by `parse_paragraph_lines`.
                b'\n' => {
                    flush_plain(&mut out, input, text_start, i, ctx)?;
                    ctx.content_budget.add_inlines(1)?;
                    out.push(Inline::LineBreak);
                    i += 1;
                    text_start = i;
                }
                // Backslash escape for ASCII punctuation.
                b'\\' if i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() => {
                    flush_plain(&mut out, input, text_start, i, ctx)?;
                    let escaped_char = &input[i + 1..i + 2];
                    push_text(&mut out, escaped_char, ctx)?;
                    i += 2;
                    text_start = i;
                }
                // HTML5 named and numeric character references (O(1) bounded lookahead).
                b'&' => {
                    if let Some((decoded, consumed_len)) = decode_html_entity_at(&input[i..]) {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        let mut buf = [0u8; 4];
                        let s = decoded.encode_utf8(&mut buf);
                        // Filter decoded entities through the same control-char / BOM / whitespace
                        // policy as plain text so XML-illegal chars never enter the AST.
                        let cleaned = collapse_inline_ws(s);
                        if !cleaned.is_empty() {
                            push_text(&mut out, &cleaned, ctx)?;
                        }
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Inline code span `` `...` ``.
                b'`' => {
                    let tick_count = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                    memo.charge_steps(tick_count, ctx)?;
                    if let Some(close_abs) =
                        find_closing_ticks_memo(input, i + tick_count, tick_count, &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        let mut code = &input[i + tick_count..close_abs];
                        if code.len() >= 2
                            && code.starts_with(' ')
                            && code.ends_with(' ')
                            && code.bytes().any(|c| c != b' ')
                        {
                            code = &code[1..code.len() - 1];
                        }
                        let cleaned = collapse_inline_ws(code);
                        if !cleaned.is_empty() {
                            push_text(&mut out, &cleaned, ctx)?;
                        }
                        i = close_abs + tick_count;
                        text_start = i;
                    } else {
                        i += tick_count;
                    }
                }
                // Inline image `![alt](src "title")`.
                b'!' if i + 1 < bytes.len() && bytes[i + 1] == b'[' => {
                    if let Some(img) = parse_inline_md_image_memo(input, i, &mut memo, ctx)? {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if let Some(img_block) =
                            self.ingest_md_image(&img.alt, &img.url, img.caption, ctx)?
                        {
                            pending_imgs.push(img_block);
                        }
                        i += img.consumed;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Footnote `[^id]` or link `[label](url)`.
                b'[' => {
                    if let Some((label, consumed_len)) = parse_footnote_ref(&input[i..]) {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if let Some(cached) = self.footnote_cache.get(label) {
                            ctx.content_budget.add_inlines(1)?;
                            if !cached.inlines.is_empty() {
                                ctx.content_budget.add_inlines(cached.inline_count)?;
                                ctx.content_budget.add_words(cached.word_count)?;
                                ctx.content_budget.add_text_bytes(cached.text_bytes)?;
                                out.push(Inline::Footnote(cached.inlines.clone()));
                            }
                        } else if let Some(def_body) = self.footnote_defs.get(label) {
                            if self.active_footnotes.contains(label) {
                                self.footnote_cycle_seen = true;
                            } else {
                                ctx.content_budget.add_inlines(1)?;
                                self.active_footnotes.insert(label.to_string());
                                let prev_cycle =
                                    std::mem::replace(&mut self.footnote_cycle_seen, false);
                                let imgs_before = pending_imgs.len();
                                let fn_lines: Vec<&str> = def_body.split('\n').collect();
                                let mut fn_inlines = Vec::new();
                                for (idx, fl) in fn_lines.iter().enumerate() {
                                    let part = self.parse_inlines(
                                        fl.trim(),
                                        depth + 1,
                                        pending_imgs,
                                        ctx,
                                    )?;
                                    append_merged_inlines(&mut fn_inlines, part);
                                    if idx + 1 < fn_lines.len() && !fn_inlines.is_empty() {
                                        ctx.content_budget.add_inlines(1)?;
                                        fn_inlines.push(Inline::LineBreak);
                                    }
                                }
                                self.active_footnotes.remove(label);
                                let hit_cycle = self.footnote_cycle_seen;
                                self.footnote_cycle_seen = prev_cycle || hit_cycle;
                                let fn_inlines = normalize_inlines(fn_inlines);
                                if !hit_cycle && pending_imgs.len() == imgs_before {
                                    let cached = CachedFootnote {
                                        inline_count: count_inline_nodes(&fn_inlines),
                                        word_count: count_inline_words(&fn_inlines),
                                        text_bytes: count_inline_bytes(&fn_inlines),
                                        inlines: fn_inlines.clone(),
                                    };
                                    self.footnote_cache.insert(label.to_string(), cached);
                                }
                                if !fn_inlines.is_empty() {
                                    out.push(Inline::Footnote(fn_inlines));
                                }
                            }
                        } else {
                            ctx.warnings.push_structured_with(|| {
                                StructuredWarning::from(WarningDetail::MarkdownUnresolvedFootnote {
                                    label: label.to_string(),
                                })
                            });
                            push_text(&mut out, &input[i..i + consumed_len], ctx)?;
                        }
                        i += consumed_len;
                        text_start = i;
                    } else if let Some((label_str, url, consumed_len)) =
                        parse_inline_md_link_memo(input, i, &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if !url.trim().is_empty() {
                            self.stats.links_stripped += 1;
                        }
                        let label_inlines =
                            self.parse_inlines(label_str, depth + 1, pending_imgs, ctx)?;
                        append_merged_inlines(&mut out, label_inlines);
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Inline HTML comment (`<!-- ... -->`) or inline HTML book subset
                // (`<br>`, `<sup>`, `<sub>`, `<em>`/`<i>`, `<strong>`/`<b>`, `<ruby><rt>`, `<s>`/`<del>`).
                b'<' => {
                    if let Some(after_open) = input[i..].strip_prefix("<!--")
                        && let Some(close_rel) = after_open.find("-->")
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        i += 4 + close_rel + 3;
                        text_start = i;
                    } else if let Some((html_inlines, consumed_len)) =
                        self.try_parse_inline_html(input, i, depth, &mut memo, pending_imgs, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        append_merged_inlines(&mut out, html_inlines);
                        i += consumed_len;
                        text_start = i;
                    } else {
                        self.note_unsupported_inline_html(input, i, &mut memo, ctx)?;
                        i += 1;
                    }
                }
                // Unstripped Pandoc inline attribute lists (`{.smallcaps}`, `{#id}`, `{key=val}`).
                b'{' => {
                    self.note_unsupported_pandoc_attr(input, i);
                    i += 1;
                }
                // Strikethrough `~~...~~` (flattened to plain text) or subscript `~token~`.
                b'~' => {
                    if bytes.get(i + 1) == Some(&b'~') {
                        if let Some(close_abs) =
                            find_delim_close_memo(input, i + 2, "~~", &mut memo, ctx)?
                            && close_abs > i + 2
                        {
                            flush_plain(&mut out, input, text_start, i, ctx)?;
                            self.stats.strikethrough_flattened += 1;
                            let inner = self.parse_inlines(
                                &input[i + 2..close_abs],
                                depth + 1,
                                pending_imgs,
                                ctx,
                            )?;
                            append_merged_inlines(&mut out, inner);
                            i = close_abs + 2;
                            text_start = i;
                        } else {
                            i += 2;
                        }
                    } else if let Some((span, consumed_len)) =
                        parse_single_token_delim_memo(input, i, b'~', &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        ctx.content_budget.add_inlines(1)?;
                        ctx.content_budget.add_text_words(span)?;
                        out.push(Inline::Subscript(span.to_string()));
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Superscript `^token^`.
                b'^' => {
                    if let Some((span, consumed_len)) =
                        parse_single_token_delim_memo(input, i, b'^', &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        ctx.content_budget.add_inlines(1)?;
                        ctx.content_budget.add_text_words(span)?;
                        out.push(Inline::Superscript(span.to_string()));
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Emphasis / Strong (`***`, `**`, `*`, `___`, `__`, `_`).
                b'*' | b'_' => {
                    let delim_byte = b;
                    let run_len = bytes[i..]
                        .iter()
                        .take(3)
                        .take_while(|&&c| c == delim_byte)
                        .count();
                    memo.charge_steps(run_len, ctx)?;
                    let no_close_after = if delim_byte == b'*' {
                        memo.no_close_star_after[run_len - 1]
                    } else {
                        memo.no_close_underscore_after[run_len - 1]
                    };
                    if i >= no_close_after {
                        i += run_len;
                        continue;
                    }
                    match find_emphasis_span_memo(input, i, delim_byte, run_len, &mut memo, ctx)? {
                        EmSpanOutcome::Matched(inner_slice, consumed_len, kind) => {
                            flush_plain(&mut out, input, text_start, i, ctx)?;
                            let children =
                                self.parse_inlines(inner_slice, depth + 1, pending_imgs, ctx)?;
                            if !children.is_empty() {
                                match kind {
                                    EmKind::Em => {
                                        ctx.content_budget.add_inlines(1)?;
                                        out.push(Inline::Emphasis(children));
                                    }
                                    EmKind::Strong => {
                                        ctx.content_budget.add_inlines(1)?;
                                        out.push(Inline::Strong(children));
                                    }
                                    EmKind::StrongEm => {
                                        ctx.content_budget.add_inlines(2)?;
                                        out.push(Inline::Strong(vec![Inline::Emphasis(children)]));
                                    }
                                }
                            }
                            i += consumed_len;
                            text_start = i;
                        }
                        EmSpanOutcome::NoCloser => {
                            if delim_byte == b'*' {
                                memo.no_close_star_after[run_len - 1] =
                                    memo.no_close_star_after[run_len - 1].min(i);
                            } else {
                                memo.no_close_underscore_after[run_len - 1] =
                                    memo.no_close_underscore_after[run_len - 1].min(i);
                            }
                            i += run_len;
                        }
                        EmSpanOutcome::CannotOpen => {
                            i += run_len;
                        }
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }

        flush_plain(&mut out, input, text_start, bytes.len(), ctx)?;
        Ok(out)
    }

    fn try_parse_inline_html(
        &mut self,
        input: &str,
        start: usize,
        depth: usize,
        memo: &mut InlineScanMemo,
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Option<(Vec<Inline>, usize)>, ImportError> {
        let bytes = input.as_bytes();
        if start + 1 >= memo.no_gt_after {
            return Ok(None);
        }
        // Scan tag name directly (bounded to `MAX_HTML_TAG_NAME_BYTES` with zero heap allocation)
        // before scanning for `>` so repeated `<` bytes reject in O(1).
        let name_start = start + 1;
        let mut name_end = name_start;
        let name_limit = bytes.len().min(name_start + MAX_HTML_TAG_NAME_BYTES + 1);
        while name_end < name_limit && bytes[name_end].is_ascii_alphabetic() {
            name_end += 1;
        }
        let name_len = name_end - name_start;
        if name_len == 0 || name_len > MAX_HTML_TAG_NAME_BYTES {
            return Ok(None);
        }
        if let Some(&delim) = bytes.get(name_end) {
            if !matches!(delim, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
                return Ok(None);
            }
        } else {
            return Ok(None);
        }
        let Some(tag) = InlineHtmlTag::parse(&input[name_start..name_end]) else {
            return Ok(None);
        };

        // Scan forward for closing `>`, aborting immediately if another `<` opens first so
        // repeated `<em ` prefixes before a single trailing `>` reject in O(1) each.
        let mut gt_abs = None;
        let mut j = name_end;
        let mut scanned = 0usize;
        while j < bytes.len() {
            scanned += 1;
            if bytes[j] == b'>' {
                gt_abs = Some(j);
                break;
            }
            if bytes[j] == b'<' {
                memo.charge_steps(scanned, ctx)?;
                return Ok(None);
            }
            j += 1;
        }
        memo.charge_steps(scanned, ctx)?;
        let Some(gt_abs) = gt_abs else {
            memo.no_gt_after = memo.no_gt_after.min(start + 1);
            return Ok(None);
        };

        if matches!(tag, InlineHtmlTag::Br) {
            ctx.content_budget.add_inlines(1)?;
            return Ok(Some((vec![Inline::LineBreak], gt_abs - start + 1)));
        }

        let after_open_abs = gt_abs + 1;
        let pair_idx = tag.pair_index();
        if after_open_abs >= memo.no_close_html_after[pair_idx] {
            return Ok(None);
        }
        let after_open = &input[after_open_abs..];
        let close_needle = tag.close_needle();
        let close_pos = find_ascii_ci(after_open, close_needle);
        memo.charge_steps(close_pos.unwrap_or(after_open.len()), ctx)?;
        let Some(close_pos) = close_pos else {
            memo.no_close_html_after[pair_idx] =
                memo.no_close_html_after[pair_idx].min(after_open_abs);
            return Ok(None);
        };
        let inner = &after_open[..close_pos];
        let total_consumed = (after_open_abs - start) + close_pos + close_needle.len();

        let inlines = match tag {
            InlineHtmlTag::Sup => {
                let text = collapse_inline_ws(&decode_html_entities(&strip_simple_tags(inner)));
                if text.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    ctx.content_budget.add_text_words(&text)?;
                    vec![Inline::Superscript(text)]
                }
            }
            InlineHtmlTag::Sub => {
                let text = collapse_inline_ws(&decode_html_entities(&strip_simple_tags(inner)));
                if text.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    ctx.content_budget.add_text_words(&text)?;
                    vec![Inline::Subscript(text)]
                }
            }
            InlineHtmlTag::Em | InlineHtmlTag::I => {
                let children = self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?;
                if children.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    vec![Inline::Emphasis(children)]
                }
            }
            InlineHtmlTag::Strong | InlineHtmlTag::B => {
                let children = self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?;
                if children.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    vec![Inline::Strong(children)]
                }
            }
            InlineHtmlTag::S | InlineHtmlTag::Del => {
                self.stats.strikethrough_flattened += 1;
                self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?
            }
            InlineHtmlTag::Ruby => parse_inline_ruby(inner, memo, ctx)?,
            InlineHtmlTag::Br => Vec::new(),
        };

        Ok(Some((inlines, total_consumed)))
    }

    /// Detects an inline HTML opening tag outside the supported book subset (such as `<span>`,
    /// `<div>`, `<small>`, `<figure>`) in O(1) bounded lookahead using `memo.no_gt_after`,
    /// recording a deduplicated warning sample without altering linear scan bounds.
    fn note_unsupported_inline_html(
        &mut self,
        input: &str,
        start: usize,
        memo: &mut InlineScanMemo,
        ctx: &mut ImportContext<'_>,
    ) -> Result<(), ImportError> {
        let bytes = input.as_bytes();
        if start + 1 >= memo.no_gt_after || start + 2 >= bytes.len() {
            return Ok(());
        }
        // Only record opening/self-closing tags here so `<span ...>...</span>` counts once.
        let name_start = start + 1;
        if !bytes[name_start].is_ascii_alphabetic() {
            return Ok(());
        }
        let mut name_end = name_start + 1;
        let name_limit = bytes.len().min(name_start + MAX_HTML_TAG_NAME_BYTES + 1);
        while name_end < name_limit
            && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
        {
            name_end += 1;
        }
        let name_len = name_end - name_start;
        if name_len == 0 || name_len > MAX_HTML_TAG_NAME_BYTES {
            return Ok(());
        }
        let Some(&delim) = bytes.get(name_end) else {
            return Ok(());
        };
        if !matches!(delim, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
            return Ok(());
        }
        let raw_name = &input[name_start..name_end];
        if InlineHtmlTag::parse(raw_name).is_some()
            || raw_name.eq_ignore_ascii_case("rt")
            || raw_name.eq_ignore_ascii_case("rp")
        {
            return Ok(());
        }
        let mut j = name_end;
        let mut scanned = 0usize;
        let mut found_gt = false;
        while j < bytes.len() {
            scanned += 1;
            if bytes[j] == b'>' {
                found_gt = true;
                break;
            }
            if bytes[j] == b'<' {
                memo.charge_steps(scanned, ctx)?;
                return Ok(());
            }
            j += 1;
        }
        memo.charge_steps(scanned, ctx)?;
        if !found_gt {
            memo.no_gt_after = memo.no_gt_after.min(start + 1);
            return Ok(());
        }
        self.stats
            .record_unsupported_markup(format!("<{}>", raw_name.to_ascii_lowercase()));
        Ok(())
    }

    /// Detects Pandoc inline attribute lists (`{.smallcaps}`, `{#id}`, `{key="val"}`) left as
    /// literal text in prose using a short bounded scan.
    fn note_unsupported_pandoc_attr(&mut self, input: &str, start: usize) {
        let bytes = input.as_bytes();
        let limit = bytes.len().min(start + 129);
        let mut j = start + 1;
        while j < limit {
            match bytes[j] {
                b'}' => {
                    let inner = input[start + 1..j].trim();
                    if is_pandoc_attr_list(inner) {
                        let sample = if inner.len() <= 24 {
                            format!("{{{inner}}}")
                        } else {
                            "{...}".to_string()
                        };
                        self.stats.record_unsupported_markup(sample);
                    }
                    return;
                }
                b'{' | b'\n' | b'\r' => return,
                _ => j += 1,
            }
        }
    }

    pub(super) fn ingest_md_image(
        &mut self,
        alt: &str,
        raw_src: &str,
        caption: Option<String>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Option<Block>, ImportError> {
        let src = raw_src.trim();
        if src.is_empty() {
            return Ok(None);
        }
        if src
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
        {
            match decode_data_image_uri(src) {
                Some((mime, img_bytes, dims)) => {
                    self.data_uri_seq += 1;
                    let ext = mime_to_ext(&mime);
                    let id_str = format!("embedded/data-image-{:04}.{ext}", self.data_uri_seq);
                    ctx.content_budget
                        .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
                    let asset_id = if matches!(dims, crate::images::ImageIntrinsicDims::Svg { .. })
                        || dims.check_pixels().is_err()
                    {
                        self.assets
                            .insert_with_dims(id_str, mime, img_bytes, Ok(dims))
                    } else {
                        // Raster pixel decode is deferred to compile/inspection (matching EPUB and DOCX).
                        self.assets.insert(id_str, mime, img_bytes)
                    };
                    return Ok(Some(Block::Image {
                        asset_id,
                        alt: alt.to_string(),
                        caption,
                    }));
                }
                None => {
                    let source = self.source_label.to_string();
                    ctx.warnings.push_structured_with(|| {
                        StructuredWarning::from(WarningDetail::EpubMalformedDataImage {
                            path: source,
                        })
                    });
                    return Ok(None);
                }
            }
        }

        if src
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
            || src
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        {
            let source = self.source_label.to_string();
            let url = short_path(src).into_owned();
            ctx.warnings.push_structured_with(|| {
                StructuredWarning::from(WarningDetail::ImportRemoteImageOmitted {
                    path: source,
                    url,
                })
            });
            return Ok(None);
        }

        if let Some(bundle) = self.bundle_zip.as_mut() {
            let source = self.source_label.to_string();
            let Some(rel_path) = sanitize_bundle_image_path(src) else {
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            };
            if let Some(existing_id) = bundle.loaded_images.get(&rel_path) {
                ctx.content_budget
                    .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
                return Ok(Some(Block::Image {
                    asset_id: existing_id.clone(),
                    alt: alt.to_string(),
                    caption,
                }));
            }
            if bundle.failed_images.contains(&rel_path) {
                return Ok(None);
            }
            if bundle.index.resolve(&rel_path).is_none() {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            }
            let mut img_bytes = Vec::new();
            read_zip_into(
                &mut bundle.archive,
                &bundle.index,
                &rel_path,
                &mut img_bytes,
                ctx.zip_budget,
            )?;
            if img_bytes.is_empty() || img_bytes.len() > MAX_IMAGE_ASSET_BYTES {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            }
            let mime_hint = guess_mime(&rel_path);
            let Some((mime, dims)) = manuscript_image(mime_hint, &img_bytes) else {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            };
            ctx.content_budget
                .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
            let asset_id = if matches!(dims, crate::images::ImageIntrinsicDims::Svg { .. })
                || dims.check_pixels().is_err()
            {
                self.assets.insert_with_dims(
                    rel_path.clone(),
                    mime.to_string(),
                    img_bytes,
                    Ok(dims),
                )
            } else {
                self.assets
                    .insert(rel_path.clone(), mime.to_string(), img_bytes)
            };
            bundle.loaded_images.insert(rel_path, asset_id.clone());
            return Ok(Some(Block::Image {
                asset_id,
                alt: alt.to_string(),
                caption,
            }));
        }

        // Strict L4/L5 parity: NEVER read relative paths from host disk!
        let local_path = short_path(src).into_owned();
        ctx.warnings.push_structured_with(|| {
            StructuredWarning::from(WarningDetail::MarkdownLocalImageOmitted { path: local_path })
        });
        Ok(None)
    }
}

/// Validates and normalizes an image path inside a Markdown ZIP bundle, strictly
/// rejecting absolute paths, Windows drive letters, NUL/control characters, and `..` traversal.
fn sanitize_bundle_image_path(raw: &str) -> Option<String> {
    let stripped = raw.split(['?', '#']).next().unwrap_or(raw).trim();
    if stripped.is_empty() || stripped.chars().any(char::is_control) {
        return None;
    }
    let decoded = percent_decode(stripped);
    if decoded.is_empty()
        || decoded.chars().any(char::is_control)
        || decoded.starts_with(['/', '\\'])
    {
        return None;
    }
    // Reject Windows drive prefixes (e.g. `C:\...` or `c:/...`) and URL schemes.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in decoded.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

#[derive(Clone, Copy)]
enum InlineHtmlTag {
    Br,
    Sup,
    Sub,
    Em,
    I,
    Strong,
    B,
    Ruby,
    S,
    Del,
}

impl InlineHtmlTag {
    fn parse(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("br") {
            Some(Self::Br)
        } else if raw.eq_ignore_ascii_case("sup") {
            Some(Self::Sup)
        } else if raw.eq_ignore_ascii_case("sub") {
            Some(Self::Sub)
        } else if raw.eq_ignore_ascii_case("em") {
            Some(Self::Em)
        } else if raw.eq_ignore_ascii_case("i") {
            Some(Self::I)
        } else if raw.eq_ignore_ascii_case("strong") {
            Some(Self::Strong)
        } else if raw.eq_ignore_ascii_case("b") {
            Some(Self::B)
        } else if raw.eq_ignore_ascii_case("ruby") {
            Some(Self::Ruby)
        } else if raw.eq_ignore_ascii_case("s") {
            Some(Self::S)
        } else if raw.eq_ignore_ascii_case("del") {
            Some(Self::Del)
        } else {
            None
        }
    }

    fn pair_index(self) -> usize {
        match self {
            Self::Sup => 0,
            Self::Sub => 1,
            Self::Em => 2,
            Self::I => 3,
            Self::Strong => 4,
            Self::B => 5,
            Self::Ruby => 6,
            Self::S => 7,
            Self::Del => 8,
            Self::Br => 0,
        }
    }

    fn close_needle(self) -> &'static str {
        match self {
            Self::Sup => "</sup>",
            Self::Sub => "</sub>",
            Self::Em => "</em>",
            Self::I => "</i>",
            Self::Strong => "</strong>",
            Self::B => "</b>",
            Self::Ruby => "</ruby>",
            Self::S => "</s>",
            Self::Del => "</del>",
            Self::Br => "",
        }
    }
}

/// Per-line memoization table and step guard guaranteeing strictly linear `O(n)` inline parsing
/// across all delimiter classes (`[`, `![`, `[^`, `<`, `` ` ``, `*`, `_`, `~~`, `~`, `^`, `(`).
pub(super) struct InlineScanMemo {
    line_steps: usize,
    pub(super) line_step_limit: usize,
    no_close_bracket_after: usize,
    no_close_paren_after: usize,
    no_gt_after: usize,
    no_close_tilde2_after: usize,
    no_close_tilde_after: usize,
    no_close_caret_after: usize,
    no_close_star_after: [usize; 3],
    no_close_underscore_after: [usize; 3],
    no_close_html_after: [usize; 9],
    img_failed_bracket_pos: Option<usize>,
    last_tick_run_pos: Option<HashMap<usize, usize>>,
    bracket_match: Option<HashMap<usize, usize>>,
    paren_match: Option<HashMap<usize, usize>>,
}

impl InlineScanMemo {
    pub(super) fn new(line_len: usize) -> Self {
        Self {
            line_steps: 0,
            line_step_limit: line_len.saturating_mul(64).max(131_072),
            no_close_bracket_after: usize::MAX,
            no_close_paren_after: usize::MAX,
            no_gt_after: usize::MAX,
            no_close_tilde2_after: usize::MAX,
            no_close_tilde_after: usize::MAX,
            no_close_caret_after: usize::MAX,
            no_close_star_after: [usize::MAX; 3],
            no_close_underscore_after: [usize::MAX; 3],
            no_close_html_after: [usize::MAX; 9],
            img_failed_bracket_pos: None,
            last_tick_run_pos: None,
            bracket_match: None,
            paren_match: None,
        }
    }

    pub(super) fn charge_steps(
        &mut self,
        steps: usize,
        ctx: &mut ImportContext<'_>,
    ) -> Result<(), ImportError> {
        let next = self.line_steps.saturating_add(steps);
        if next > self.line_step_limit {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {} inline parser steps on a single line); simplify or split the source first",
                self.line_step_limit
            )));
        }
        self.line_steps = next;
        ctx.content_budget.add_inline_steps(steps)
    }
}

pub(super) fn parse_standalone_md_image(s: &str) -> Option<(String, String, Option<String>)> {
    let after_bang = s.strip_prefix("![")?;
    let close_bracket = find_unescaped_byte(after_bang.as_bytes(), b']').0?;
    let alt = &after_bang[..close_bracket];
    let after_bracket = &after_bang[close_bracket + 1..];
    let after_paren = after_bracket.strip_prefix('(')?;
    let close_paren = find_matching_paren_simple(after_paren)?;
    let consumed = 2 + close_bracket + 1 + 1 + close_paren + 1;
    if consumed != s.len() {
        return None;
    }
    let dest_raw = after_paren[..close_paren].trim();
    let (url, title) = split_dest_and_title(dest_raw);
    Some((unescape_punctuation(alt), url, title))
}

/// Undoes CommonMark backslash escapes (`\` before ASCII punctuation) in image alt text and
/// titles, which the parser otherwise keeps verbatim. Without it each Markdown round trip adds
/// another backslash before every `\`, `[`, `]` and `"` the exporter escaped.
fn unescape_punctuation(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
            && next.is_ascii_punctuation()
        {
            out.push(next);
            chars.next();
        } else {
            out.push(ch);
        }
    }
    out
}

struct ParsedInlineMdImage {
    alt: String,
    url: String,
    caption: Option<String>,
    consumed: usize,
}

fn parse_inline_md_image_memo(
    input: &str,
    start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<ParsedInlineMdImage>, ImportError> {
    let bytes = input.as_bytes();
    let alt_start = start + 2;
    if alt_start >= memo.no_close_bracket_after {
        return Ok(None);
    }
    if let Some(failed_rb) = memo.img_failed_bracket_pos {
        if alt_start <= failed_rb {
            return Ok(None);
        }
        memo.img_failed_bracket_pos = None;
    }
    let (found, scanned) = find_unescaped_byte(&bytes[alt_start..], b']');
    memo.charge_steps(scanned, ctx)?;
    let Some(close_rel) = found else {
        memo.no_close_bracket_after = memo.no_close_bracket_after.min(alt_start);
        return Ok(None);
    };
    let close_bracket = alt_start + close_rel;
    if bytes.get(close_bracket + 1) != Some(&b'(') {
        memo.img_failed_bracket_pos = Some(close_bracket);
        return Ok(None);
    }
    let paren_start = close_bracket + 2;
    let Some(close_paren) = find_matching_paren_memo(input, paren_start, memo, ctx)? else {
        memo.img_failed_bracket_pos = Some(close_bracket);
        return Ok(None);
    };
    let alt = &input[alt_start..close_bracket];
    let dest_raw = input[paren_start..close_paren].trim();
    let (url, caption) = split_dest_and_title(dest_raw);
    let consumed = close_paren + 1 - start;
    Ok(Some(ParsedInlineMdImage {
        alt: unescape_punctuation(alt),
        url,
        caption,
        consumed,
    }))
}

fn build_bracket_match_map(
    input: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<HashMap<usize, usize>, ImportError> {
    let bytes = input.as_bytes();
    memo.charge_steps(bytes.len(), ctx)?;
    let mut stack: Vec<usize> = Vec::new();
    let mut map = HashMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            stack.push(i);
        } else if bytes[i] == b']'
            && let Some(open) = stack.pop()
        {
            map.insert(open, i);
        }
        i += 1;
    }
    Ok(map)
}

fn build_paren_match_map(
    input: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<HashMap<usize, usize>, ImportError> {
    let bytes = input.as_bytes();
    memo.charge_steps(bytes.len(), ctx)?;
    let mut stack: Vec<usize> = Vec::new();
    let mut map = HashMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'(' {
            stack.push(i);
        } else if bytes[i] == b')'
            && let Some(open) = stack.pop()
        {
            map.insert(open, i);
        }
        i += 1;
    }
    Ok(map)
}

fn parse_inline_md_link_memo<'s>(
    input: &'s str,
    start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<(&'s str, String, usize)>, ImportError> {
    let bytes = input.as_bytes();
    let label_start = start + 1;
    if label_start >= memo.no_close_bracket_after {
        return Ok(None);
    }

    let close_bracket = if let Some(ref map) = memo.bracket_match {
        let Some(&rb) = map.get(&start) else {
            return Ok(None);
        };
        rb
    } else {
        let mut depth = 1usize;
        let mut saw_close_bracket = false;
        let mut found = None;
        let mut i = label_start;
        let mut scanned = 0usize;
        while i < bytes.len() {
            scanned += 1;
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'[' {
                depth += 1;
            } else if bytes[i] == b']' {
                saw_close_bracket = true;
                depth -= 1;
                if depth == 0 {
                    found = Some(i);
                    break;
                }
            }
            i += 1;
        }
        memo.charge_steps(scanned, ctx)?;
        let Some(rb) = found else {
            if !saw_close_bracket {
                memo.no_close_bracket_after = memo.no_close_bracket_after.min(label_start);
            } else if scanned > 64 {
                memo.bracket_match = Some(build_bracket_match_map(input, memo, ctx)?);
            }
            return Ok(None);
        };
        if bytes.get(rb + 1) != Some(&b'(') && scanned > 64 && memo.bracket_match.is_none() {
            memo.bracket_match = Some(build_bracket_match_map(input, memo, ctx)?);
        }
        rb
    };

    if bytes.get(close_bracket + 1) != Some(&b'(') {
        return Ok(None);
    }
    let paren_start = close_bracket + 2;
    let Some(close_paren) = find_matching_paren_memo(input, paren_start, memo, ctx)? else {
        return Ok(None);
    };
    let label = &input[label_start..close_bracket];
    let dest_raw = input[paren_start..close_paren].trim();
    let (url, _) = split_dest_and_title(dest_raw);
    let consumed = close_paren + 1 - start;
    Ok(Some((label, url, consumed)))
}

fn parse_footnote_ref(s: &str) -> Option<(&str, usize)> {
    let after = s.strip_prefix("[^")?;
    let search_bytes = &after.as_bytes()[..after.len().min(129)];
    let close = search_bytes.iter().position(|&b| b == b']')?;
    let label = &after[..close];
    if label.is_empty()
        || label.len() > 128
        || label
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return None;
    }
    // Do not confuse a footnote definition `[^id]:` or a link `[^id](url)`.
    if after.as_bytes().get(close + 1).is_some_and(|&b| b == b':') {
        return None;
    }
    Some((label, 2 + close + 1))
}

fn find_unescaped_byte(bytes: &[u8], needle: u8) -> (Option<usize>, usize) {
    let mut i = 0usize;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == needle {
            return (Some(i), scanned);
        }
        i += 1;
    }
    (None, scanned)
}

fn find_matching_paren_simple(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let mut saw_dest = false;
    let mut prev_was_ws = false;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            if in_quote.is_none() {
                saw_dest = true;
                prev_was_ws = false;
            }
            i += 2;
            continue;
        }
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
                prev_was_ws = false;
            }
            i += 1;
            continue;
        }
        if depth == 1 && saw_dest && prev_was_ws && (b == b'"' || b == b'\'') {
            in_quote = Some(b);
            prev_was_ws = false;
        } else if b == b'(' {
            depth += 1;
            saw_dest = true;
            prev_was_ws = false;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
            prev_was_ws = false;
        } else if b.is_ascii_whitespace() {
            prev_was_ws = true;
        } else {
            saw_dest = true;
            prev_was_ws = false;
        }
        i += 1;
    }
    None
}

fn find_matching_paren_memo(
    input: &str,
    paren_start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if paren_start >= memo.no_close_paren_after {
        return Ok(None);
    }
    if let Some(ref map) = memo.paren_match {
        return Ok(map.get(&(paren_start - 1)).copied());
    }
    let bytes = input.as_bytes();
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let mut saw_dest = false;
    let mut prev_was_ws = false;
    let mut saw_quote = false;
    let mut saw_close_paren = false;
    let mut i = paren_start;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            if in_quote.is_none() {
                saw_dest = true;
                prev_was_ws = false;
            }
            i += 2;
            continue;
        }
        if let Some(q) = in_quote {
            if b == b')' {
                saw_close_paren = true;
            }
            if b == q {
                in_quote = None;
                prev_was_ws = false;
            }
            i += 1;
            continue;
        }
        // Only open a link title quote after ASCII whitespace following the destination so an
        // apostrophe inside a URL (`https://x.test/Don't_Stop`) never swallows prose or poisons
        // the closing-paren memo.
        if depth == 1 && saw_dest && prev_was_ws && (b == b'"' || b == b'\'') {
            saw_quote = true;
            in_quote = Some(b);
            prev_was_ws = false;
        } else if b == b'(' {
            depth += 1;
            saw_dest = true;
            prev_was_ws = false;
        } else if b == b')' {
            saw_close_paren = true;
            depth -= 1;
            if depth == 0 {
                memo.charge_steps(scanned, ctx)?;
                return Ok(Some(i));
            }
            prev_was_ws = false;
        } else if b.is_ascii_whitespace() {
            prev_was_ws = true;
        } else {
            saw_dest = true;
            prev_was_ws = false;
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if !saw_close_paren {
        memo.no_close_paren_after = memo.no_close_paren_after.min(paren_start);
    } else if !saw_quote && scanned > 64 {
        memo.paren_match = Some(build_paren_match_map(input, memo, ctx)?);
    }
    Ok(None)
}

fn split_dest_and_title(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some(after_lt) = trimmed.strip_prefix('<')
        && let Some(gt) = after_lt.find('>')
    {
        let url = after_lt[..gt].trim().to_string();
        let rest = after_lt[gt + 1..].trim();
        let title = parse_quoted_title(rest);
        return (url, title);
    }
    // Split on first whitespace outside quotes.
    if let Some(ws_idx) = trimmed.find(char::is_whitespace) {
        let url = trimmed[..ws_idx].to_string();
        let rest = trimmed[ws_idx..].trim();
        let title = parse_quoted_title(rest);
        (url, title)
    } else {
        (trimmed.to_string(), None)
    }
}

fn parse_quoted_title(s: &str) -> Option<String> {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('(') && s.ends_with(')')))
    {
        let inner = s[1..s.len() - 1].trim();
        (!inner.is_empty()).then(|| unescape_punctuation(inner))
    } else {
        None
    }
}

fn find_closing_ticks_memo(
    input: &str,
    search_start: usize,
    count: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if let Some(ref last_map) = memo.last_tick_run_pos
        && last_map.get(&count).copied().unwrap_or(0) < search_start
    {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    let mut i = search_start;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            scanned += run.saturating_sub(1);
            if run == count {
                memo.charge_steps(scanned, ctx)?;
                return Ok(Some(i));
            }
            i += run;
        } else {
            i += 1;
        }
    }
    memo.charge_steps(scanned, ctx)?;
    if memo.last_tick_run_pos.is_none() {
        let mut last_map = HashMap::new();
        let mut j = 0usize;
        while j < bytes.len() {
            if bytes[j] == b'`' {
                let run = bytes[j..].iter().take_while(|&&c| c == b'`').count();
                last_map.insert(run, j);
                j += run;
            } else {
                j += 1;
            }
        }
        memo.charge_steps(bytes.len(), ctx)?;
        memo.last_tick_run_pos = Some(last_map);
    }
    Ok(None)
}

fn find_delim_close_memo(
    input: &str,
    search_start: usize,
    delim: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if delim == "~~" && search_start >= memo.no_close_tilde2_after {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    let d_bytes = delim.as_bytes();
    let mut i = search_start;
    let mut scanned = 0usize;
    while i + d_bytes.len() <= bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if &bytes[i..i + d_bytes.len()] == d_bytes {
            memo.charge_steps(scanned, ctx)?;
            return Ok(Some(i));
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if delim == "~~" {
        memo.no_close_tilde2_after = memo.no_close_tilde2_after.min(search_start);
    }
    Ok(None)
}

fn parse_single_token_delim_memo<'s>(
    input: &'s str,
    start: usize,
    delim: u8,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<(&'s str, usize)>, ImportError> {
    let no_close_after = if delim == b'~' {
        memo.no_close_tilde_after
    } else {
        memo.no_close_caret_after
    };
    if start + 1 >= no_close_after {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    if bytes.get(start).copied() != Some(delim) || bytes.get(start + 1).copied() == Some(delim) {
        return Ok(None);
    }
    let mut i = start + 1;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            memo.charge_steps(scanned, ctx)?;
            return Ok(None);
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == delim {
            memo.charge_steps(scanned, ctx)?;
            if i == start + 1 {
                return Ok(None);
            }
            return Ok(Some((&input[start + 1..i], i + 1 - start)));
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if delim == b'~' {
        memo.no_close_tilde_after = memo.no_close_tilde_after.min(start + 1);
    } else {
        memo.no_close_caret_after = memo.no_close_caret_after.min(start + 1);
    }
    Ok(None)
}

#[derive(Clone, Copy)]
enum EmKind {
    Em,
    Strong,
    StrongEm,
}

enum EmSpanOutcome<'s> {
    Matched(&'s str, usize, EmKind),
    CannotOpen,
    NoCloser,
}

fn find_emphasis_span_memo<'s>(
    input: &'s str,
    start: usize,
    delim: u8,
    run_len: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<EmSpanOutcome<'s>, ImportError> {
    let bytes = input.as_bytes();
    // Intraword underscore guard: `_` cannot open emphasis immediately after an alphanumeric char.
    if delim == b'_' && prev_char_is_alnum(input, start) {
        return Ok(EmSpanOutcome::CannotOpen);
    }
    // Opening delimiter cannot be immediately followed by whitespace.
    let content_start = start + run_len;
    let Some(first_inner) = input[content_start..].chars().next() else {
        return Ok(EmSpanOutcome::CannotOpen);
    };
    if first_inner.is_whitespace() {
        return Ok(EmSpanOutcome::CannotOpen);
    }

    let kind = match run_len {
        3 => EmKind::StrongEm,
        2 => EmKind::Strong,
        _ => EmKind::Em,
    };

    let mut i = content_start;
    let mut scanned = 0usize;
    let mut in_inner_strong = false;
    while i + run_len <= bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            memo.charge_steps(scanned + ticks, ctx)?;
            scanned = 0;
            if let Some(close_abs) = find_closing_ticks_memo(input, i + ticks, ticks, memo, ctx)? {
                i = close_abs + ticks;
                continue;
            }
            i += ticks;
            continue;
        }
        if bytes[i] == delim {
            let close_run = bytes[i..].iter().take_while(|&&c| c == delim).count();
            scanned += close_run.saturating_sub(1);
            if i > content_start {
                let prev_ch = input[..i].chars().next_back();
                let next_pos = i + close_run;
                let next_ch = input[next_pos..].chars().next();
                let can_close_full = prev_ch.is_some_and(|c| !c.is_whitespace())
                    && !(delim == b'_' && next_ch.is_some_and(char::is_alphanumeric));
                let can_open_run = next_ch.is_some_and(|c| !c.is_whitespace())
                    && !(delim == b'_' && prev_ch.is_some_and(char::is_alphanumeric));

                if run_len == 1 {
                    if close_run == 1 {
                        if can_close_full {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    } else if close_run == 2 {
                        // Track paired `**...**` / `__...__` inside `*...*` / `_..._` so a
                        // single-delimiter emphasis span never closes prematurely on an inner
                        // strong closer (`*italic with **bold** inside*`).
                        if in_inner_strong && can_close_full {
                            in_inner_strong = false;
                            i += close_run;
                            continue;
                        }
                        if !in_inner_strong && can_open_run {
                            in_inner_strong = true;
                            i += close_run;
                            continue;
                        }
                        if can_close_full && !can_open_run {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    } else if close_run >= 3 {
                        if in_inner_strong && can_close_full {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i + 2],
                                i + 3 - start,
                                kind,
                            ));
                        }
                        if can_close_full && !can_open_run {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    }
                } else if close_run >= run_len {
                    let end_pos = i + run_len;
                    let intraword_close = delim == b'_' && next_char_is_alnum(input, end_pos);
                    if prev_ch.is_some_and(|c| !c.is_whitespace()) && !intraword_close {
                        memo.charge_steps(scanned, ctx)?;
                        return Ok(EmSpanOutcome::Matched(
                            &input[content_start..i],
                            end_pos - start,
                            kind,
                        ));
                    }
                }
            }
            i += close_run;
            continue;
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    Ok(EmSpanOutcome::NoCloser)
}

fn prev_char_is_alnum(s: &str, byte_idx: usize) -> bool {
    s[..byte_idx]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
}

fn next_char_is_alnum(s: &str, byte_idx: usize) -> bool {
    s[byte_idx..]
        .chars()
        .next()
        .is_some_and(char::is_alphanumeric)
}

fn starts_with_ascii_ci(s: &str, prefix_lower: &str) -> bool {
    let sb = s.as_bytes();
    let pb = prefix_lower.as_bytes();
    sb.len() >= pb.len()
        && sb[..pb.len()]
            .iter()
            .zip(pb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
}

fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    for i in 0..=h.len() - n.len() {
        if h[i..i + n.len()]
            .iter()
            .zip(n.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            return Some(i);
        }
    }
    None
}

fn strip_simple_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out
}

fn parse_inline_ruby(
    inner: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Vec<Inline>, ImportError> {
    // Supports `<ruby>BASE<rt>RT</rt></ruby>` and optional `<rp>(</rp>` / `<rp>)</rp>` / multiple pairs.
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut no_close_rp_after = usize::MAX;
    while pos < inner.len() {
        memo.charge_steps(1, ctx)?;
        let rest = &inner[pos..];
        let Some(rt_open) = find_ascii_ci(rest, "<rt") else {
            memo.charge_steps(rest.len(), ctx)?;
            let stripped = strip_rp_and_tags(rest, memo, ctx)?;
            let tail = collapse_inline_ws(&decode_html_entities(&stripped));
            if !tail.is_empty() {
                push_text(&mut out, &tail, ctx)?;
            }
            break;
        };
        memo.charge_steps(rt_open + 3, ctx)?;
        let base_raw = &rest[..rt_open];
        let base_stripped = strip_rp_and_tags(base_raw, memo, ctx)?;
        let base = collapse_inline_ws(&decode_html_entities(&base_stripped))
            .trim()
            .to_string();
        let after_rt_start = &rest[rt_open..];
        let Some(gt) = after_rt_start.find('>') else {
            memo.charge_steps(after_rt_start.len(), ctx)?;
            if !base.is_empty() {
                push_text(&mut out, &base, ctx)?;
            }
            break;
        };
        memo.charge_steps(gt + 1, ctx)?;
        let after_gt = &after_rt_start[gt + 1..];
        let (rt_text, next_pos) = if let Some(rt_close) = find_ascii_ci(after_gt, "</rt>") {
            memo.charge_steps(rt_close + 5, ctx)?;
            (
                &after_gt[..rt_close],
                Some(pos + rt_open + gt + 1 + rt_close + 5),
            )
        } else {
            // HTML5 permits omitting `</rt>` before `</ruby>` (e.g. `<ruby>大阪<rt>おおさか</ruby>`).
            memo.charge_steps(after_gt.len(), ctx)?;
            (after_gt, None)
        };
        let rt_stripped = strip_rp_and_tags(rt_text, memo, ctx)?;
        let annotation = collapse_inline_ws(&decode_html_entities(&rt_stripped))
            .trim()
            .to_string();
        if !base.is_empty() && !annotation.is_empty() {
            ctx.content_budget.add_inlines(1)?;
            ctx.content_budget.add_text_words(&base)?;
            ctx.content_budget.add_text_words(&annotation)?;
            out.push(Inline::Ruby { base, annotation });
        } else if !base.is_empty() {
            push_text(&mut out, &base, ctx)?;
        } else if !annotation.is_empty() {
            push_text(&mut out, &annotation, ctx)?;
        }
        let Some(advance_to) = next_pos else {
            break;
        };
        pos = advance_to;
        // Consume any trailing `<rp>...</rp>` immediately following `</rt>` in O(1) prefix checks.
        loop {
            let trimmed = inner[pos..].trim_start();
            pos = inner.len() - trimmed.len();
            if !starts_with_ascii_ci(trimmed, "<rp") {
                break;
            }
            memo.charge_steps(3, ctx)?;
            if pos >= no_close_rp_after {
                break;
            }
            if let Some(rp_close) = find_ascii_ci(trimmed, "</rp>") {
                memo.charge_steps(rp_close + 5, ctx)?;
                pos += rp_close + 5;
            } else {
                memo.charge_steps(trimmed.len(), ctx)?;
                no_close_rp_after = no_close_rp_after.min(pos);
                break;
            }
        }
    }
    Ok(out)
}

fn strip_rp_and_tags(
    s: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<String, ImportError> {
    let mut cleaned = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let Some(rp_open) = find_ascii_ci(rest, "<rp") else {
            memo.charge_steps(rest.len(), ctx)?;
            cleaned.push_str(rest);
            break;
        };
        memo.charge_steps(rp_open + 3, ctx)?;
        cleaned.push_str(&rest[..rp_open]);
        if let Some(rp_close) = find_ascii_ci(&rest[rp_open..], "</rp>") {
            memo.charge_steps(rp_close + 5, ctx)?;
            rest = &rest[rp_open + rp_close + 5..];
        } else {
            memo.charge_steps(rest.len() - rp_open, ctx)?;
            cleaned.push_str(&rest[rp_open..]);
            break;
        }
    }
    Ok(strip_simple_tags(&cleaned))
}

fn push_text(
    out: &mut Vec<Inline>,
    text: &str,
    ctx: &mut ImportContext<'_>,
) -> Result<(), ImportError> {
    if text.is_empty() {
        return Ok(());
    }
    ctx.content_budget.add_text_words(text)?;
    if let Some(Inline::Text(prev)) = out.last_mut() {
        if prev.ends_with(' ') && text.starts_with(' ') {
            prev.push_str(text.trim_start_matches(' '));
        } else {
            prev.push_str(text);
        }
    } else {
        ctx.content_budget.add_inlines(1)?;
        out.push(Inline::Text(text.to_string()));
    }
    Ok(())
}

fn append_merged_inlines(dst: &mut Vec<Inline>, src: Vec<Inline>) {
    for inl in src {
        match (dst.last_mut(), inl) {
            (Some(Inline::Text(prev)), Inline::Text(next)) => {
                if prev.ends_with(' ') && next.starts_with(' ') {
                    prev.push_str(next.trim_start_matches(' '));
                } else {
                    prev.push_str(&next);
                }
            }
            (_, other) => dst.push(other),
        }
    }
}

/// Decodes a single HTML5 numeric or named character reference at the start of `s` (which must
/// begin with `&`) in O(1) bounded lookahead. Returns `(decoded_char, bytes_consumed)`.
fn decode_html_entity_at(s: &str) -> Option<(char, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'&') || bytes.len() < 3 {
        return None;
    }
    if bytes[1] == b'#' {
        if bytes.len() >= 4 && matches!(bytes[2], b'x' | b'X') {
            let mut end = 3usize;
            let limit = bytes.len().min(3 + 6);
            while end < limit && bytes[end].is_ascii_hexdigit() {
                end += 1;
            }
            if end > 3 && bytes.get(end) == Some(&b';') {
                let cp = u32::from_str_radix(&s[3..end], 16).ok()?;
                let ch = if cp == 0 {
                    '\u{FFFD}'
                } else {
                    char::from_u32(cp).unwrap_or('\u{FFFD}')
                };
                return Some((ch, end + 1));
            }
            return None;
        }
        let mut end = 2usize;
        let limit = bytes.len().min(2 + 7);
        while end < limit && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end > 2 && bytes.get(end) == Some(&b';') {
            let cp = s[2..end].parse::<u32>().ok()?;
            let ch = if cp == 0 {
                '\u{FFFD}'
            } else {
                char::from_u32(cp).unwrap_or('\u{FFFD}')
            };
            return Some((ch, end + 1));
        }
        return None;
    }
    if !bytes[1].is_ascii_alphabetic() {
        return None;
    }
    let mut end = 2usize;
    let limit = bytes.len().min(1 + 12);
    while end < limit && bytes[end].is_ascii_alphanumeric() {
        end += 1;
    }
    if bytes.get(end) != Some(&b';') {
        return None;
    }
    let name = &s[1..end];
    let ch = lookup_html5_book_entity(name)?;
    Some((ch, end + 1))
}

fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some((ch, consumed)) = decode_html_entity_at(&s[i..])
        {
            out.push_str(&s[plain_start..i]);
            out.push(ch);
            i += consumed;
            plain_start = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[plain_start..]);
    out
}

fn lookup_html5_book_entity(name: &str) -> Option<char> {
    Some(match name {
        // Core XML/HTML markup entities
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        // Whitespace and bidi/joiner controls
        "nbsp" => '\u{00A0}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "hairsp" => '\u{200A}',
        "numsp" => '\u{2007}',
        "puncsp" => '\u{2008}',
        "shy" => '\u{00AD}',
        "zwnj" => '\u{200C}',
        "zwj" => '\u{200D}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        // Typography, dashes, quotes, and editorial punctuation
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "horbar" => '\u{2015}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "sbquo" => '\u{201A}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "bdquo" => '\u{201E}',
        "laquo" => '\u{00AB}',
        "raquo" => '\u{00BB}',
        "lsaquo" => '\u{2039}',
        "rsaquo" => '\u{203A}',
        "bull" => '\u{2022}',
        "middot" => '\u{00B7}',
        "dagger" => '\u{2020}',
        "Dagger" => '\u{2021}',
        "sect" => '\u{00A7}',
        "para" => '\u{00B6}',
        "permil" => '\u{2030}',
        "prime" => '\u{2032}',
        "Prime" => '\u{2033}',
        "iexcl" => '\u{00A1}',
        "iquest" => '\u{00BF}',
        "brvbar" => '\u{00A6}',
        "oline" => '\u{203E}',
        "frasl" => '\u{2044}',
        // Legal, currency, math, and book symbols
        "copy" | "COPY" => '\u{00A9}',
        "reg" | "REG" => '\u{00AE}',
        "trade" | "TRADE" => '\u{2122}',
        "times" => '\u{00D7}',
        "divide" => '\u{00F7}',
        "minus" => '\u{2212}',
        "plusmn" => '\u{00B1}',
        "deg" => '\u{00B0}',
        "frac12" => '\u{00BD}',
        "frac14" => '\u{00BC}',
        "frac34" => '\u{00BE}',
        "sup1" => '\u{00B9}',
        "sup2" => '\u{00B2}',
        "sup3" => '\u{00B3}',
        "ordf" => '\u{00AA}',
        "ordm" => '\u{00BA}',
        "micro" => '\u{00B5}',
        "not" => '\u{00AC}',
        "macr" => '\u{00AF}',
        "acute" => '\u{00B4}',
        "cedil" => '\u{00B8}',
        "uml" => '\u{00A8}',
        "curren" => '\u{00A4}',
        "cent" => '\u{00A2}',
        "pound" => '\u{00A3}',
        "yen" => '\u{00A5}',
        "euro" => '\u{20AC}',
        "larr" => '\u{2190}',
        "uarr" => '\u{2191}',
        "rarr" => '\u{2192}',
        "darr" => '\u{2193}',
        "harr" => '\u{2194}',
        "infin" => '\u{221E}',
        "ne" => '\u{2260}',
        "le" => '\u{2264}',
        "ge" => '\u{2265}',
        "asymp" => '\u{2248}',
        "equiv" => '\u{2261}',
        "radic" => '\u{221A}',
        "sum" => '\u{2211}',
        "prod" => '\u{220F}',
        "int" => '\u{222B}',
        "part" => '\u{2202}',
        "loz" => '\u{25CA}',
        "spades" => '\u{2660}',
        "clubs" => '\u{2663}',
        "hearts" => '\u{2665}',
        "diams" => '\u{2666}',
        "check" => '\u{2713}',
        "cross" => '\u{2717}',
        // Common Latin-1 and European diacritics
        "Agrave" => '\u{00C0}',
        "Aacute" => '\u{00C1}',
        "Acirc" => '\u{00C2}',
        "Atilde" => '\u{00C3}',
        "Auml" => '\u{00C4}',
        "Aring" => '\u{00C5}',
        "AElig" => '\u{00C6}',
        "Ccedil" => '\u{00C7}',
        "Egrave" => '\u{00C8}',
        "Eacute" => '\u{00C9}',
        "Ecirc" => '\u{00CA}',
        "Euml" => '\u{00CB}',
        "Igrave" => '\u{00CC}',
        "Iacute" => '\u{00CD}',
        "Icirc" => '\u{00CE}',
        "Iuml" => '\u{00CF}',
        "ETH" => '\u{00D0}',
        "Ntilde" => '\u{00D1}',
        "Ograve" => '\u{00D2}',
        "Oacute" => '\u{00D3}',
        "Ocirc" => '\u{00D4}',
        "Otilde" => '\u{00D5}',
        "Ouml" => '\u{00D6}',
        "Oslash" => '\u{00D8}',
        "Ugrave" => '\u{00D9}',
        "Uacute" => '\u{00DA}',
        "Ucirc" => '\u{00DB}',
        "Uuml" => '\u{00DC}',
        "Yacute" => '\u{00DD}',
        "THORN" => '\u{00DE}',
        "szlig" => '\u{00DF}',
        "agrave" => '\u{00E0}',
        "aacute" => '\u{00E1}',
        "acirc" => '\u{00E2}',
        "atilde" => '\u{00E3}',
        "auml" => '\u{00E4}',
        "aring" => '\u{00E5}',
        "aelig" => '\u{00E6}',
        "ccedil" => '\u{00E7}',
        "egrave" => '\u{00E8}',
        "eacute" => '\u{00E9}',
        "ecirc" => '\u{00EA}',
        "euml" => '\u{00EB}',
        "igrave" => '\u{00EC}',
        "iacute" => '\u{00ED}',
        "icirc" => '\u{00EE}',
        "iuml" => '\u{00EF}',
        "eth" => '\u{00F0}',
        "ntilde" => '\u{00F1}',
        "ograve" => '\u{00F2}',
        "oacute" => '\u{00F3}',
        "ocirc" => '\u{00F4}',
        "otilde" => '\u{00F5}',
        "ouml" => '\u{00F6}',
        "oslash" => '\u{00F8}',
        "ugrave" => '\u{00F9}',
        "uacute" => '\u{00FA}',
        "ucirc" => '\u{00FB}',
        "uuml" => '\u{00FC}',
        "yacute" => '\u{00FD}',
        "thorn" => '\u{00FE}',
        "yuml" => '\u{00FF}',
        "OElig" => '\u{0152}',
        "oelig" => '\u{0153}',
        "Scaron" => '\u{0160}',
        "scaron" => '\u{0161}',
        "Yuml" => '\u{0178}',
        _ => return None,
    })
}
