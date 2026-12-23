use std::borrow::Cow;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::importer::budget::{ImportContentBudget, format_bounded_display};
use quire_core::importer::postprocess::{
    collapse_title_ws, collapse_ws, has_ruby_or_footnote, is_text_scene_break,
    normalize_inlines as trim_inlines, strip_leading_list_bullet,
};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{Block, Inline, TAB_STOP_COLUMNS, TextAlign};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::fields::{
    ActiveField, FieldKind, GeneratedFields, classify_field_instr, count_field,
    field_suppresses_output, forget_generated_contents, in_generated_contents,
    starts_with_contents_field,
};
use super::runs::{
    count_non_footnote_inline_nodes, extract_omath_text, inlines_plain_text,
    inlines_plain_text_without_footnotes, parse_run,
};
use super::{
    DocxListInfo, DocxParseContext, DocxStats, ParsedItem, ParsedParagraph, PendingDeletedMarkPara,
    flush_pending_deleted_mark_para, flush_pending_drop_cap, parse_sect_pr,
};
use crate::opc::{RelTarget, attr_id, attr_value, local_name, rel_id, skip_subtree};
use crate::styles::{
    MAX_STYLE_ID_BYTES, QuireStyle, RawParagraphProps, RawRunProps, ResolvedParagraphStyle,
    apply_p_pr_tag,
};

fn heading_already_has_prefix(plain: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let plain_low = plain.to_ascii_lowercase();
    let prefix_low = prefix.to_ascii_lowercase();
    let Some(rest) = plain_low.strip_prefix(&prefix_low) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let next_ch = rest.chars().next().unwrap_or(' ');
    if next_ch.is_alphanumeric() {
        return false;
    }
    // Single bare ASCII letter prefixes (e.g. "I", "A") must be followed by a heading-number
    // separator (".", ":", ")", "-", "–", "—") so titles like "I Am Legend" or "A Tale of Two Cities"
    // are not treated as already prefixed.
    if prefix.len() == 1 && prefix.chars().all(|c| c.is_ascii_alphabetic()) {
        let trimmed = rest.trim_start();
        return trimmed
            .chars()
            .next()
            .is_some_and(|c| matches!(c, '.' | ':' | ')' | '-' | '\u{2013}' | '\u{2014}'));
    }
    next_ch.is_whitespace()
        || matches!(
            next_ch,
            '.' | ':' | ')' | '-' | '\u{2013}' | '\u{2014}' | '/'
        )
}

#[derive(Default)]
pub(super) struct ParsedParaRaw {
    pub(super) style_id: Option<String>,
    direct_p_pr: RawParagraphProps,
    is_drop_cap: bool,
    has_vml_hr: bool,
    has_page_or_column_break: bool,
    para_mark_deleted: bool,
    /// The paragraph belongs to a book layout around the manuscript, so it holds nothing here.
    pub(super) is_generated: bool,
    ends_section: bool,
    pub(super) inlines: Vec<Inline>,
    pub(super) images: Vec<Block>,
}

impl ParsedParaRaw {
    /// Whether the paragraph holds anything but spaces and line breaks.
    fn has_content(&self) -> bool {
        !self.images.is_empty() || !inlines_plain_text(&self.inlines).trim().is_empty()
    }
}

/// The list (`w:num`) that a paragraph is in and its level there, or `None` when it is in none.
pub(super) fn list_level<R: Read + std::io::Seek>(
    ctx: &DocxParseContext<'_, R>,
    raw: &ParsedParaRaw,
    style: &ResolvedParagraphStyle,
) -> Option<(String, u8)> {
    let direct = &raw.direct_p_pr;
    let num_id = direct.num_id.as_ref().or(style.p_pr.num_id.as_ref())?;
    if num_id == "0" {
        return None;
    }
    let ilvl = direct
        .ilvl
        .or_else(|| {
            ctx.numbering
                .style_level(num_id, raw.style_id.as_deref(), ctx.styles)
        })
        .or(style.p_pr.ilvl)
        .unwrap_or(0);
    Some((num_id.clone(), ilvl))
}

impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
    /// Whether the paragraph in `style_id`, whose runs come next in `reader`, belongs to a book
    /// layout. Word sets the lines of a contents list in styles of its own, which the writer's
    /// contents have too, so such a line counts only in a list that Quire generated.
    fn is_generated_paragraph(&self, style_id: &str, reader: &Reader<&[u8]>) -> bool {
        self.styles.is_generated(style_id)
            || (self.styles.is_contents_entry(style_id)
                && (in_generated_contents(&self.field_stack)
                    || (self.follows_contents_title && starts_with_contents_field(reader.clone()))))
    }

    /// Notes what `raw`, a paragraph of the body, means for a generated contents list. The list
    /// runs to the end of its field. If that is lost, it runs to the end of its section or to the
    /// first paragraph of the manuscript, so it can never take in the text after it.
    fn follow_generated_contents(&mut self, raw: &ParsedParaRaw, style: &ResolvedParagraphStyle) {
        let is_of_manuscript =
            !raw.is_generated && (raw.has_content() || style.names_manuscript_part());
        if is_of_manuscript || raw.ends_section {
            self.end_generated_contents();
        } else if raw.is_generated {
            self.follows_contents_title = (raw.style_id.as_deref())
                .is_some_and(|id| self.styles.is_generated_contents_title(id));
        }
    }

    /// Ends a generated contents list, also one that has only its title yet.
    pub(super) fn end_generated_contents(&mut self) {
        forget_generated_contents(&mut self.field_stack);
        self.follows_contents_title = false;
    }
}

/// Adds the paragraph to `items` and returns whether it gave the book anything. The length of
/// `items` cannot tell: the paragraph may wait for the next one, join the one before it, or caption
/// a picture, and an empty paragraph can release one that waited. A paragraph of spaces that waits
/// gives nothing: its space only parts the words on either side.
pub(super) fn parse_body_paragraph<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    items: &mut Vec<ParsedItem>,
) -> Result<bool, ImportError> {
    let started_suppressed = field_suppresses_output(&ctx.field_stack);
    let mut raw = parse_raw_paragraph(reader, depth, ctx)?;
    let resolved = ctx.styles.resolve_paragraph(raw.style_id.as_deref());
    ctx.follow_generated_contents(&raw, &resolved);
    if raw.is_generated {
        return Ok(false);
    }
    if (started_suppressed || field_suppresses_output(&ctx.field_stack))
        && raw.inlines.is_empty()
        && raw.images.is_empty()
    {
        return Ok(false);
    }

    let eff_p_pr: Cow<'_, RawParagraphProps> = if raw.direct_p_pr.is_empty() {
        Cow::Borrowed(&resolved.p_pr)
    } else {
        let mut merged = resolved.p_pr.clone();
        merged.merge_from(&raw.direct_p_pr);
        Cow::Owned(merged)
    };

    // Record language from paragraph style if present.
    if let Some(ref lang) = eff_p_pr.r_pr.lang {
        ctx.stats.record_lang(lang);
    }

    let is_bidi = eff_p_pr.bidi.unwrap_or(false);
    let quire_style = resolved.quire_style;
    if matches!(quire_style, Some(QuireStyle::SceneBreak))
        && raw.images.is_empty()
        && !has_ruby_or_footnote(&raw.inlines)
    {
        flush_pending_deleted_mark_para(ctx, items)?;
        flush_pending_drop_cap(ctx, items);
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::SceneBreak);
        return Ok(true);
    }
    let direct_outline_lvl = raw.direct_p_pr.outline_lvl.filter(|&v| v <= 8);

    // Non-Quire heading level (`1..=9`): effective `outlineLvl` (`0..=8`) takes precedence;
    // explicit `outlineLvl == 9` clears inherited outline level; fallback to `Heading1..6` name.
    let heading_level = if quire_style.is_some() {
        None
    } else if let Some(ol) = eff_p_pr.outline_lvl {
        if ol <= 8 { Some(ol + 1) } else { None }
    } else {
        resolved.heading_name_level
    };
    let is_structural_heading = heading_level.is_some()
        || matches!(
            quire_style,
            Some(QuireStyle::Container(_) | QuireStyle::Leaf(_) | QuireStyle::Subheading(_))
        );

    let start_edge = if is_bidi {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let (align, align_explicit) = match quire_style {
        Some(QuireStyle::Align(a)) => {
            // Direct `<w:jc>` overrides `QuireAlign*` style alignment so user edits in Word stick.
            if let Some(direct_jc) = raw.direct_p_pr.jc {
                let over = direct_jc.to_text_align(is_bidi);
                (over, over.is_some())
            } else {
                (Some(a), true)
            }
        }
        Some(QuireStyle::LiteralParagraph) => {
            let a = eff_p_pr.jc.and_then(|jc| jc.to_text_align(is_bidi));
            (a, a.is_some())
        }
        _ => {
            let a = eff_p_pr.jc.and_then(|jc| jc.to_text_align(is_bidi));
            // Style-level start-edge resets on headings/quotes (e.g. `Heading1` / `Quote` overriding
            // justified `Normal`) are default alignment, not explicit author overrides.
            let cleaned = if raw.direct_p_pr.jc.is_none()
                && (is_structural_heading || resolved.is_quote)
                && a == Some(start_edge)
            {
                None
            } else {
                a
            };
            // A direct `w:jc` that departs from the alignment the style sets is the author's (a
            // left paragraph in justified body text) and stays, however many paragraphs have one.
            // Where the style sets none, or the same one, a direct start edge only restates the
            // default, as some converters do on every paragraph, and
            // `suppress_dominant_start_edge_alignment` decides for the whole document.
            let overrides_style = a.is_some()
                && raw.direct_p_pr.jc.is_some()
                && resolved
                    .p_pr
                    .jc
                    .is_some_and(|style_jc| style_jc.to_text_align(is_bidi) != a);
            (cleaned, overrides_style)
        }
    };

    let list_level = list_level(ctx, &raw, &resolved);
    let is_list = !is_structural_heading && list_level.is_some();
    let is_code = resolved.is_code && !is_structural_heading && !is_list;
    let is_quote = !is_structural_heading
        && !is_list
        && (resolved.is_quote
            || (eff_p_pr.ind_left.unwrap_or(0) >= 540
                && (eff_p_pr.ind_right.unwrap_or(0) >= 360
                    || eff_p_pr.has_left_border == Some(true))));

    // Tracked deletion of paragraph mark (`<w:pPr><w:rPr><w:del/>`): join this plain
    // paragraph with the immediately following plain paragraph while preserving inter-paragraph spaces.
    let is_mergeable_plain_para = !is_structural_heading
        && !is_list
        && !resolved.is_title
        && !resolved.is_subtitle
        && !resolved.is_caption
        && !is_code
        && !raw.is_drop_cap
        && !(raw.inlines.is_empty() && raw.images.is_empty());

    let mut effective_align = align;
    let mut effective_align_explicit = align_explicit;
    let mut effective_quire_style = quire_style;
    let mut effective_is_quote = is_quote;

    if is_mergeable_plain_para {
        if let Some(mut pending) = ctx.pending_deleted_mark_para.take() {
            let has_content = raw.has_content();
            pending.inlines.extend(std::mem::take(&mut raw.inlines));
            pending.images.extend(std::mem::take(&mut raw.images));
            if raw.para_mark_deleted {
                ctx.pending_deleted_mark_para = Some(pending);
                return Ok(has_content);
            }
            raw.inlines = pending.inlines;
            raw.images = pending.images;
            if effective_align.is_none() {
                effective_align = pending.align;
                effective_align_explicit = pending.align_explicit;
            }
            if effective_quire_style.is_none() {
                effective_quire_style = pending.quire_style;
            }
            effective_is_quote = effective_is_quote || pending.is_quote;
        } else if raw.para_mark_deleted {
            let has_content = raw.has_content();
            // Merge any held drop-cap into raw inlines before deferring for paragraph join.
            if let Some(mut dc) = ctx.pending_drop_cap.take() {
                ctx.stats.drop_caps_flattened = ctx.stats.drop_caps_flattened.saturating_add(1);
                dc.extend(std::mem::take(&mut raw.inlines));
                raw.inlines = dc;
            }
            ctx.pending_deleted_mark_para = Some(PendingDeletedMarkPara {
                inlines: raw.inlines,
                images: raw.images,
                align: effective_align,
                align_explicit: effective_align_explicit,
                quire_style: effective_quire_style,
                is_quote: effective_is_quote,
            });
            return Ok(has_content);
        }
    } else if !(raw.inlines.is_empty() && raw.images.is_empty() && raw.para_mark_deleted) {
        flush_pending_deleted_mark_para(ctx, items)?;
    }

    let mut inlines = if is_code {
        code_inlines(merge_inlines(raw.inlines))
    } else {
        trim_inlines(merge_inlines(raw.inlines))
    };
    if raw.has_page_or_column_break {
        while matches!(inlines.first(), Some(Inline::LineBreak)) {
            inlines.remove(0);
        }
        while matches!(inlines.last(), Some(Inline::LineBreak)) {
            inlines.pop();
        }
        inlines = trim_inlines(inlines);
    }
    let mut plain = collapse_title_ws(&inlines_plain_text_without_footnotes(&inlines));

    // Handle auto-numbered headings (`w:numPr` on heading paragraph or inherited from heading style).
    // A heading deleted together with its mark is gone, and has no number.
    let is_deleted = raw.para_mark_deleted && inlines.is_empty() && raw.images.is_empty();
    if is_structural_heading
        && !is_deleted
        && let Some((num_id, ilvl)) = &list_level
        && let Some(prefix) = ctx
            .numbering_tracker
            .heading_prefix(ctx.numbering, num_id, *ilvl)
    {
        if plain.is_empty() {
            if inlines.is_empty() {
                inlines = vec![Inline::Text(prefix.clone())];
            } else {
                let mut prefixed = vec![Inline::Text(prefix.clone())];
                prefixed.extend(inlines);
                inlines = trim_inlines(merge_inlines(prefixed));
            }
            plain = prefix;
        } else if !heading_already_has_prefix(&plain, &prefix) {
            let mut prefixed = vec![Inline::Text(format!("{prefix} "))];
            prefixed.extend(inlines);
            inlines = trim_inlines(merge_inlines(prefixed));
            plain = collapse_title_ws(&inlines_plain_text_without_footnotes(&inlines));
        }
    }

    // Drop-cap frame paragraph: hold and merge onto the immediately following prose paragraph.
    if raw.is_drop_cap && !inlines.is_empty() && raw.images.is_empty() && !is_structural_heading {
        flush_pending_drop_cap(ctx, items);
        ctx.pending_drop_cap = Some(inlines);
        return Ok(true);
    }

    // Horizontal-rule scene break (`w:pBdr/w:bottom` or `w:pBdr/w:top` or `<v:rect o:hr="t"/>`) on empty paragraph.
    if inlines.is_empty() && raw.images.is_empty() {
        if raw.has_vml_hr || eff_p_pr.has_horiz_border == Some(true) {
            flush_pending_deleted_mark_para(ctx, items)?;
            flush_pending_drop_cap(ctx, items);
            ctx.content_budget.add_blocks(1)?;
            items.push(ParsedItem::SceneBreak);
            return Ok(true);
        }
        // Keep non-deleted empty headings (`Heading 1..6` and `Quire*` container/leaf styles)
        // so the shared Outline IR enforces pure local chapter/subheading rules and preserves
        // untitled `Quire*` headings across DOCX round trips.
        let keep_empty_heading = heading_level.is_some_and(|l| (1..=6).contains(&l))
            || matches!(
                quire_style,
                Some(QuireStyle::Container(_) | QuireStyle::Leaf(_))
            );
        // An empty code paragraph is a blank line of the code block it sits in.
        if !(keep_empty_heading || is_code) || raw.para_mark_deleted {
            return Ok(false);
        }
    }

    // The book keeps the paragraph from here on, so one in a list has its number, also as a picture
    // or a caption, which do not show it.
    let list_info = list_level
        .filter(|_| is_list)
        .map(|(num_id, ilvl)| DocxListInfo {
            number: ctx
                .numbering_tracker
                .list_number(ctx.numbering, &num_id, ilvl),
            num_id,
            ilvl,
        });

    // Images-only paragraph (no text): emit `Block::Image`s cleanly so following `Caption` attaches.
    if inlines.is_empty() && !raw.images.is_empty() {
        flush_pending_drop_cap(ctx, items);
        for img in raw.images {
            ctx.content_budget.add_blocks(1)?;
            items.push(ParsedItem::Image(img));
        }
        return Ok(true);
    }

    // Non-empty text paragraph: check Caption attachment to an immediately preceding uncaptioned Image.
    if resolved.is_caption
        && !is_structural_heading
        && raw.images.is_empty()
        && matches!(
            items.last(),
            Some(ParsedItem::Image(Block::Image { caption: None, .. }))
        )
    {
        flush_pending_drop_cap(ctx, items);
        if let Some(ParsedItem::Image(Block::Image { caption, .. })) = items.last_mut()
            && caption.is_none()
        {
            *caption = Some(collapse_title_ws(&inlines_plain_text(&inlines)));
            return Ok(true);
        }
    }

    // Merge held drop-cap frame runs onto the start of this regular prose paragraph.
    let can_accept_drop_cap = !is_structural_heading
        && !is_list
        && !is_code
        && !resolved.is_title
        && !resolved.is_subtitle;
    if can_accept_drop_cap && let Some(mut dc) = ctx.pending_drop_cap.take() {
        ctx.stats.drop_caps_flattened = ctx.stats.drop_caps_flattened.saturating_add(1);
        dc.extend(inlines);
        inlines = trim_inlines(merge_inlines(dc));
        plain = collapse_title_ws(&inlines_plain_text_without_footnotes(&inlines));
    } else if ctx.pending_drop_cap.is_some() {
        flush_pending_drop_cap(ctx, items);
    }

    // Standalone typographic scene-break paragraph (e.g. `* * *`, `***`).
    if !is_structural_heading
        && !is_list
        && !is_code
        && !effective_is_quote
        && !resolved.is_title
        && !resolved.is_subtitle
        && !resolved.is_caption
        && !matches!(effective_quire_style, Some(QuireStyle::LiteralParagraph))
        && raw.images.is_empty()
        && is_text_scene_break(&plain)
        && !has_ruby_or_footnote(&inlines)
    {
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::SceneBreak);
        return Ok(true);
    }

    // Track paragraph bidi counts on body prose for RTL document detection.
    if !is_structural_heading && !plain.is_empty() {
        if is_bidi {
            ctx.stats.rtl_paragraphs = ctx.stats.rtl_paragraphs.saturating_add(1);
        } else {
            ctx.stats.ltr_paragraphs = ctx.stats.ltr_paragraphs.saturating_add(1);
        }
    }

    if let Some(info) = &list_info {
        if info.ilvl > 0 {
            ctx.stats.nested_lists_flattened = ctx.stats.nested_lists_flattened.saturating_add(1);
        }
        if !matches!(effective_quire_style, Some(QuireStyle::LiteralListItem)) {
            strip_leading_list_bullet(&mut inlines);
        }
        plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));
    }

    ctx.content_budget.add_blocks(1)?;
    // Footnote references are already billed pre-clone in `parse_run`; bill only
    // non-footnote inlines and text here so budget counts stay exact without double-charging.
    ctx.content_budget
        .add_inlines(count_non_footnote_inline_nodes(&inlines))?;
    if !plain.is_empty() {
        ctx.content_budget.add_text_words(&plain)?;
    }
    if is_code {
        let extra_tab_bytes = count_inline_tabs(&inlines).saturating_mul(TAB_STOP_COLUMNS);
        if extra_tab_bytes > 0 {
            ctx.content_budget.add_text_bytes(extra_tab_bytes)?;
        }
    }

    items.push(ParsedItem::Paragraph(ParsedParagraph {
        inlines,
        plain,
        align: effective_align,
        align_explicit: effective_align_explicit,
        quire_style: effective_quire_style,
        direct_outline_lvl,
        heading_level,
        is_title: resolved.is_title,
        is_subtitle: resolved.is_subtitle,
        is_quote: effective_is_quote,
        is_code,
        list_info,
    }));

    for img in raw.images {
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::Image(img));
    }
    Ok(true)
}

/// Counts tab characters stored in non-footnote inline text so code-paragraph tab expansion
/// is charged against `ImportContentBudget` before `normalize_preformatted` expands them.
fn count_inline_tabs(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(s) => s.bytes().filter(|&b| b == b'\t').count(),
            Inline::Emphasis(children) | Inline::Strong(children) => count_inline_tabs(children),
            _ => 0,
        })
        .sum()
}

/// The inlines of a code paragraph: every space and tab stays intact (matching Markdown and
/// `model::normalize_preformatted`, which expands tabs across each line and drops outer blank
/// lines).
fn code_inlines(mut inlines: Vec<Inline>) -> Vec<Inline> {
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
    inlines
}

pub(super) fn parse_raw_paragraph<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
) -> Result<ParsedParaRaw, ImportError> {
    let para_depth = *depth;
    let mut out = ParsedParaRaw::default();
    let mut in_p_pr = false;
    let mut in_p_pr_r_pr = false;
    let mut in_num_pr = false;
    let mut in_p_bdr = false;
    let styles = ctx.styles;
    let mut cached_para_run_ctx: Option<(Cow<'_, RawRunProps>, bool)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());

                if in_p_pr {
                    match loc {
                        b"pPrChange" | b"rPrChange" | b"sectPrChange" => {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                        b"rPr" => in_p_pr_r_pr = true,
                        b"del" if in_p_pr_r_pr => {
                            out.para_mark_deleted = true;
                            ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                        b"numPr" => in_num_pr = true,
                        b"pBdr" => in_p_bdr = true,
                        b"sectPr" => {
                            apply_para_prop_tag(&e, in_num_pr, in_p_bdr, &mut out)?;
                            parse_sect_pr(
                                reader,
                                depth,
                                ctx.part_path,
                                ctx.content_budget,
                                ctx.stats,
                            )?;
                        }
                        _ if !in_p_pr_r_pr => {
                            apply_para_prop_tag(&e, in_num_pr, in_p_bdr, &mut out)?;
                        }
                        _ => {}
                    }
                    continue;
                }

                match loc {
                    b"pPr" if *depth == para_depth + 1 => {
                        in_p_pr = true;
                    }
                    b"r" => {
                        let (base_r_pr, preserve_tabs) =
                            cached_para_run_ctx.get_or_insert_with(|| {
                                let r = styles.resolve_paragraph(out.style_id.as_deref());
                                let eff_outline =
                                    out.direct_p_pr.outline_lvl.or(r.p_pr.outline_lvl);
                                let eff_num = out
                                    .direct_p_pr
                                    .num_id
                                    .as_deref()
                                    .or(r.p_pr.num_id.as_deref())
                                    .filter(|id| !id.is_empty() && *id != "0");
                                let is_heading_style = r.heading_name_level.is_some()
                                    || eff_outline.is_some_and(|v| v <= 8)
                                    || matches!(
                                        r.quire_style,
                                        Some(
                                            QuireStyle::Container(_)
                                                | QuireStyle::Leaf(_)
                                                | QuireStyle::Subheading(_)
                                        )
                                    );
                                let preserve_tabs =
                                    r.is_code && !is_heading_style && eff_num.is_none();
                                let r_pr = if is_heading_style
                                    && (r.p_pr.r_pr.bold.is_some()
                                        || r.p_pr.r_pr.bold_cs.is_some()
                                        || r.p_pr.r_pr.italic.is_some()
                                        || r.p_pr.r_pr.italic_cs.is_some())
                                {
                                    // Heading paragraph styles visually style the whole heading (e.g. bold
                                    // Heading 2 or italic Heading 6); only run/character-level formatting
                                    // inside the heading is semantic inline Strong/Emphasis.
                                    let mut stripped = r.p_pr.r_pr.clone();
                                    stripped.bold = None;
                                    stripped.bold_cs = None;
                                    stripped.italic = None;
                                    stripped.italic_cs = None;
                                    Cow::Owned(stripped)
                                } else {
                                    match r {
                                        Cow::Borrowed(r) => Cow::Borrowed(&r.p_pr.r_pr),
                                        Cow::Owned(r) => Cow::Owned(r.p_pr.r_pr),
                                    }
                                };
                                (r_pr, preserve_tabs)
                            });
                        parse_run(
                            reader,
                            depth,
                            ctx,
                            base_r_pr.as_ref(),
                            *preserve_tabs,
                            &mut out.inlines,
                            &mut out.images,
                            &mut out.has_vml_hr,
                            &mut out.has_page_or_column_break,
                        )?;
                    }
                    b"del" | b"moveFrom" => {
                        ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"ins" | b"moveTo" => {
                        ctx.stats.track_insertions = ctx.stats.track_insertions.saturating_add(1);
                    }
                    b"hyperlink" => {
                        if let Some(rid) = rel_id(&e, &[b"r:id"])?
                            && let Some(rel) = ctx.rels.by_id.get(&rid)
                            && matches!(rel.target, RelTarget::External(_))
                        {
                            ctx.stats.links_stripped = ctx.stats.links_stripped.saturating_add(1);
                        }
                    }
                    b"dir" => {
                        if let Some(val) = attr_value(&e, b"val")?
                            && val.eq_ignore_ascii_case("rtl")
                        {
                            ctx.stats.dir_rtl_seen = true;
                        }
                    }
                    b"bdo" => {
                        ctx.stats.bidi_overrides_flattened =
                            ctx.stats.bidi_overrides_flattened.saturating_add(1);
                        if let Some(val) = attr_value(&e, b"val")?
                            && val.eq_ignore_ascii_case("rtl")
                        {
                            ctx.stats.dir_rtl_seen = true;
                        }
                    }
                    b"fldSimple" => {
                        let instr = attr_value(&e, b"instr")?.unwrap_or_default();
                        let kind = classify_field_instr(&instr);
                        count_field(kind, ctx.stats);
                        if kind == FieldKind::Drop {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                    }
                    b"oMathPara" | b"oMath" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let eq_text = extract_omath_text(
                                reader,
                                depth,
                                ctx.part_path,
                                ctx.content_budget,
                            )?;
                            ctx.stats.equations_flattened =
                                ctx.stats.equations_flattened.saturating_add(1);
                            if !eq_text.is_empty() {
                                out.inlines.push(Inline::Text(eq_text));
                            }
                        } else {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                    }
                    b"AlternateContent" => ctx.open_alternate(*depth),
                    b"Choice" | b"Fallback" if ctx.branch_is_superseded(*depth) => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"Choice" | b"Fallback" => {
                        ctx.open_branch(*depth, out.images.len() + out.inlines.len());
                    }
                    // Transparent wrappers (`w:sdt`, `w:sdtContent`, `w:smartTag`, `w:customXml`, etc.)
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                if in_p_pr && in_p_pr_r_pr && local_name(e.name().into_inner()) == b"del" {
                    out.para_mark_deleted = true;
                    ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                } else if in_p_pr && !in_p_pr_r_pr {
                    apply_para_prop_tag(&e, in_num_pr, in_p_bdr, &mut out)?;
                } else if !in_p_pr && local_name(e.name().into_inner()) == b"fldSimple" {
                    let instr = attr_value(&e, b"instr")?.unwrap_or_default();
                    count_field(classify_field_instr(&instr), ctx.stats);
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                let loc = local_name(e.name().into_inner());
                if in_p_pr {
                    match loc {
                        b"rPr" => in_p_pr_r_pr = false,
                        b"numPr" => in_num_pr = false,
                        b"pBdr" => in_p_bdr = false,
                        b"pPr" if *depth == para_depth => {
                            in_p_pr = false;
                            in_p_pr_r_pr = false;
                            in_num_pr = false;
                            in_p_bdr = false;
                            out.is_generated = out
                                .style_id
                                .as_deref()
                                .is_some_and(|id| ctx.is_generated_paragraph(id, reader));
                            if out.is_generated {
                                out.inlines.clear();
                                out.images.clear();
                                skip_generated_runs(
                                    reader,
                                    depth,
                                    para_depth,
                                    ctx.part_path,
                                    ctx.content_budget,
                                    &mut ctx.field_stack,
                                    ctx.stats,
                                )?;
                                break;
                            }
                        }
                        _ => {}
                    }
                } else {
                    match loc {
                        b"Choice" | b"Fallback" => {
                            ctx.close_branch(*depth + 1, out.images.len() + out.inlines.len());
                        }
                        b"AlternateContent" => ctx.close_alternate(*depth + 1),
                        _ => {}
                    }
                }
                if *depth < para_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(
                    ctx.part_path,
                    &err,
                )));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Reads past the runs of a paragraph that a book layout generated. Nothing in it is counted, so
/// no warning speaks of a page number or a picture that the manuscript never had.
pub(super) fn skip_generated_runs(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    para_depth: usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
    field_stack: &mut Vec<ActiveField>,
    stats: &mut DocxStats,
) -> Result<(), ImportError> {
    let mut fields = GeneratedFields::default();
    let mut in_instr = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|err| ImportError::Parse(format_bounded_display(part_path, &err)))?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                let is_start = matches!(event, Event::Start(_));
                match local_name(e.name().into_inner()) {
                    b"fldChar" => fields.follow(e, field_stack, stats)?,
                    b"instrText" => in_instr = is_start,
                    _ => {}
                }
                if is_start {
                    *depth += 1;
                }
            }
            Event::Text(text) if in_instr => fields.read_instr(text.as_ref()),
            Event::End(e) => {
                if local_name(e.name().into_inner()) == b"instrText" {
                    in_instr = false;
                }
                *depth = depth.saturating_sub(1);
                if *depth < para_depth {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    fields.finish(field_stack);
    Ok(())
}

fn apply_para_prop_tag(
    e: &BytesStart<'_>,
    in_num_pr: bool,
    in_p_bdr: bool,
    out: &mut ParsedParaRaw,
) -> Result<(), ImportError> {
    match local_name(e.name().into_inner()) {
        b"pStyle" => {
            if let Some(v) = attr_id(e, b"val", MAX_STYLE_ID_BYTES)? {
                out.style_id = Some(v);
            }
        }
        b"framePr" => {
            if let Some(dc) = attr_value(e, b"dropCap")?
                && matches!(dc.to_ascii_lowercase().as_str(), "drop" | "margin")
            {
                out.is_drop_cap = true;
            }
        }
        b"sectPr" => out.ends_section = true,
        _ => apply_p_pr_tag(e, in_num_pr, in_p_bdr, &mut out.direct_p_pr)?,
    }
    Ok(())
}
