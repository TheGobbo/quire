use std::borrow::Cow;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::Event;

use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog, format_bounded_display};
use quire_core::importer::postprocess::{collapse_ws, normalize_inlines as trim_inlines};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{Block, Inline};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::fields::{
    ActiveField, FieldKind, MAX_FIELD_INSTR_BYTES, classify_field_instr, count_field,
    field_in_instruction, field_suppresses_output, flush_unterminated_fields, handle_fld_char,
};
use super::media::{parse_drawing, parse_pict};
use super::{AltContentFrame, DocxParseContext, DocxStats, RunParserEnv, handled_alt_counter};
use crate::opc::{
    RelTarget, attr_value, attr_value_capped, attr_value_qualified, decode_xml_ref, local_name,
    skip_subtree,
};
use crate::styles::{MAX_STYLE_ID_BYTES, RawRunProps, VertAlign};

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_run<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    base_r_pr: &RawRunProps,
    preserve_tabs: bool,
    out_inlines: &mut Vec<Inline>,
    out_images: &mut Vec<Block>,
    has_vml_hr: &mut bool,
    has_page_or_column_break: &mut bool,
) -> Result<(), ImportError> {
    let run_depth = *depth;
    let mut in_r_pr = false;
    let mut char_style_id: Option<String> = None;
    let mut direct_r_pr = RawRunProps::default();
    let mut in_text = false;
    let mut in_instr_text = false;
    let mut raw_pieces: Vec<RunPiece> = Vec::new();
    let mut alt_stack: Vec<AltContentFrame> = Vec::new();

    enum RunPiece {
        Text(String),
        LineBreak,
        Ruby { base: String, annotation: String },
        Footnote(Vec<Inline>),
    }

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
                if in_r_pr {
                    if loc == b"rPrChange" {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    } else if loc == b"rStyle" {
                        char_style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    } else {
                        direct_r_pr.apply_child_tag(&e)?;
                    }
                    continue;
                }
                match loc {
                    b"rPr" if *depth == run_depth + 1 => in_r_pr = true,
                    b"t" => in_text = true,
                    b"instrText" => in_instr_text = true,
                    b"fldChar" => {
                        handle_fld_char(&e, &mut ctx.field_stack, ctx.stats)?;
                    }
                    b"tab" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let tab_text = if preserve_tabs { "\t" } else { " " };
                            raw_pieces.push(RunPiece::Text(tab_text.to_string()));
                        }
                    }
                    b"br" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let ty = attr_value(&e, b"type")?.unwrap_or_default();
                            if matches!(ty.as_str(), "page" | "column") {
                                *has_page_or_column_break = true;
                            }
                            raw_pieces.push(RunPiece::LineBreak);
                        }
                    }
                    b"cr" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            raw_pieces.push(RunPiece::LineBreak);
                        }
                    }
                    b"ruby" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let (base, annotation) =
                                parse_ruby(reader, depth, ctx.part_path, ctx.content_budget)?;
                            if !base.is_empty() {
                                raw_pieces.push(RunPiece::Ruby { base, annotation });
                            }
                        } else {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                    }
                    b"drawing" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            parse_drawing(reader, depth, ctx, out_images)?;
                        } else {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                    }
                    b"pict" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            parse_pict(reader, depth, ctx, out_images, has_vml_hr)?;
                        } else {
                            skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        }
                    }
                    b"AlternateContent" => {
                        alt_stack.push(AltContentFrame {
                            in_choice: false,
                            choice_start_images: out_images.len(),
                            choice_start_inlines: raw_pieces.len(),
                            choice_start_handled: handled_alt_counter(ctx.stats),
                            choice_yielded: false,
                        });
                    }
                    b"Choice" => {
                        if let Some(frame) = alt_stack.last_mut() {
                            frame.in_choice = true;
                            frame.choice_start_images = out_images.len();
                            frame.choice_start_inlines = raw_pieces.len();
                            frame.choice_start_handled = handled_alt_counter(ctx.stats);
                        }
                    }
                    b"Fallback" if alt_stack.last().is_some_and(|f| f.choice_yielded) => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"footnoteReference" => {
                        if !field_suppresses_output(&ctx.field_stack)
                            && let Some(id) = attr_value_capped(&e, b"id", 64)?
                            && let Some(inls) = ctx.resolve_note_ref(false, &id)?
                        {
                            raw_pieces.push(RunPiece::Footnote(inls));
                        }
                    }
                    b"endnoteReference" => {
                        if !field_suppresses_output(&ctx.field_stack)
                            && let Some(id) = attr_value_capped(&e, b"id", 64)?
                            && let Some(inls) = ctx.resolve_note_ref(true, &id)?
                        {
                            raw_pieces.push(RunPiece::Footnote(inls));
                        }
                    }
                    b"delText" | b"delInstrText" => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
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
                let loc = local_name(e.name().into_inner());
                if in_r_pr {
                    if loc == b"rStyle" {
                        char_style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    } else {
                        direct_r_pr.apply_child_tag(&e)?;
                    }
                    continue;
                }
                match loc {
                    b"fldChar" => {
                        handle_fld_char(&e, &mut ctx.field_stack, ctx.stats)?;
                    }
                    b"tab" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let tab_text = if preserve_tabs { "\t" } else { " " };
                            raw_pieces.push(RunPiece::Text(tab_text.to_string()));
                        }
                    }
                    b"br" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let ty = attr_value(&e, b"type")?.unwrap_or_default();
                            if matches!(ty.as_str(), "page" | "column") {
                                *has_page_or_column_break = true;
                            }
                            raw_pieces.push(RunPiece::LineBreak);
                        }
                    }
                    b"cr" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            raw_pieces.push(RunPiece::LineBreak);
                        }
                    }
                    b"noBreakHyphen" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            raw_pieces.push(RunPiece::Text("\u{2011}".to_string()));
                        }
                    }
                    b"softHyphen" => {
                        // Stripped cleanly so Typst hyphenation governs line breaks.
                    }
                    b"sym" => {
                        if !field_suppresses_output(&ctx.field_stack) {
                            let font = attr_value(&e, b"font")?.unwrap_or_default();
                            let code = attr_value(&e, b"char")?.unwrap_or_default();
                            if let Some(ch) = map_word_symbol(&font, &code) {
                                raw_pieces.push(RunPiece::Text(ch.to_string()));
                            } else {
                                ctx.stats.symbols_omitted =
                                    ctx.stats.symbols_omitted.saturating_add(1);
                            }
                        }
                    }
                    b"footnoteReference" => {
                        if !field_suppresses_output(&ctx.field_stack)
                            && let Some(id) = attr_value_capped(&e, b"id", 64)?
                            && let Some(inls) = ctx.resolve_note_ref(false, &id)?
                        {
                            raw_pieces.push(RunPiece::Footnote(inls));
                        }
                    }
                    b"endnoteReference" => {
                        if !field_suppresses_output(&ctx.field_stack)
                            && let Some(id) = attr_value_capped(&e, b"id", 64)?
                            && let Some(inls) = ctx.resolve_note_ref(true, &id)?
                        {
                            raw_pieces.push(RunPiece::Footnote(inls));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let t = e.as_ref();
                if in_instr_text && field_in_instruction(&ctx.field_stack) {
                    if let Some(top) = ctx.field_stack.last_mut()
                        && top.instr.len() < MAX_FIELD_INSTR_BYTES
                    {
                        let rem = MAX_FIELD_INSTR_BYTES.saturating_sub(top.instr.len());
                        let take: String = t.chars().take(rem).collect();
                        top.instr.push_str(&take);
                    }
                } else if in_text && !field_suppresses_output(&ctx.field_stack) {
                    raw_pieces.push(RunPiece::Text(t.to_string()));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(decoded) = decode_xml_ref(&e) {
                    if in_instr_text && field_in_instruction(&ctx.field_stack) {
                        if let Some(top) = ctx.field_stack.last_mut()
                            && top.instr.len() < MAX_FIELD_INSTR_BYTES
                        {
                            top.instr.push_str(&decoded);
                        }
                    } else if in_text && !field_suppresses_output(&ctx.field_stack) {
                        raw_pieces.push(RunPiece::Text(decoded));
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if in_text && !field_suppresses_output(&ctx.field_stack) {
                    raw_pieces.push(RunPiece::Text(e.as_ref().to_string()));
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                let loc = local_name(e.name().into_inner());
                if in_r_pr && loc == b"rPr" && *depth == run_depth {
                    in_r_pr = false;
                } else {
                    match loc {
                        b"t" => in_text = false,
                        b"instrText" => in_instr_text = false,
                        b"Choice" => {
                            if let Some(frame) = alt_stack.last_mut() {
                                frame.in_choice = false;
                                if out_images.len() > frame.choice_start_images
                                    || raw_pieces.len() > frame.choice_start_inlines
                                    || handled_alt_counter(ctx.stats) > frame.choice_start_handled
                                {
                                    frame.choice_yielded = true;
                                }
                            }
                        }
                        b"AlternateContent" => {
                            alt_stack.pop();
                        }
                        _ => {}
                    }
                }
                if *depth < run_depth {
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

    if raw_pieces.is_empty() {
        return Ok(());
    }

    // Merge effective run properties: docDefaults/paraStyle -> charStyle -> direct rPr.
    let eff: Cow<'_, RawRunProps> = if char_style_id.is_none() && direct_r_pr.is_empty() {
        Cow::Borrowed(base_r_pr)
    } else {
        let mut merged = base_r_pr.clone();
        if let Some(ref cid) = char_style_id {
            merged.merge_from(ctx.styles.resolve_character_r_pr(cid));
        }
        merged.merge_from(&direct_r_pr);
        Cow::Owned(merged)
    };

    if let Some(ref lang) = eff.lang {
        ctx.stats.record_lang(lang);
    }

    let has_visible_text = raw_pieces.iter().any(|p| {
        matches!(p, RunPiece::Text(s) if !s.trim().is_empty()) || matches!(p, RunPiece::Ruby { .. })
    });

    // `w:vanish` omits hidden text (matching Word print output); `w:webHidden` is preserved.
    if eff.vanish == Some(true) {
        if has_visible_text {
            ctx.stats.hidden_text_omitted = ctx.stats.hidden_text_omitted.saturating_add(1);
        }
        return Ok(());
    }
    if eff.caps == Some(true) && has_visible_text {
        ctx.stats.text_casing_flattened = ctx.stats.text_casing_flattened.saturating_add(1);
    }
    if eff.strike == Some(true) && has_visible_text {
        ctx.stats.strikethrough_flattened = ctx.stats.strikethrough_flattened.saturating_add(1);
    }

    let bold = eff.effective_bold();
    let italic = eff.effective_italic();
    let vert = eff.vert_align.unwrap_or(VertAlign::Baseline);

    for piece in raw_pieces {
        match piece {
            RunPiece::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                let base = match vert {
                    VertAlign::Superscript => Inline::Superscript(s),
                    VertAlign::Subscript => Inline::Subscript(s),
                    VertAlign::Baseline => Inline::Text(s),
                };
                out_inlines.push(wrap_inline_style(base, bold, italic));
            }
            RunPiece::LineBreak => out_inlines.push(Inline::LineBreak),
            RunPiece::Ruby { base, annotation } => {
                out_inlines.push(wrap_inline_style(
                    Inline::Ruby { base, annotation },
                    bold,
                    italic,
                ));
            }
            RunPiece::Footnote(inls) => {
                out_inlines.push(Inline::Footnote(inls));
            }
        }
    }
    Ok(())
}

fn wrap_inline_style(mut node: Inline, bold: bool, italic: bool) -> Inline {
    if matches!(node, Inline::Superscript(_) | Inline::Subscript(_)) {
        return node;
    }
    if italic {
        node = Inline::Emphasis(vec![node]);
    }
    if bold {
        node = Inline::Strong(vec![node]);
    }
    node
}

fn parse_ruby(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<(String, String), ImportError> {
    let target_depth = *depth;
    let mut in_rt = false;
    let mut in_base = false;
    let mut in_t = false;
    let mut rt = String::new();
    let mut base = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                match local_name(e.name().into_inner()) {
                    b"rt" => in_rt = true,
                    b"rubyBase" => in_base = true,
                    b"t" => in_t = true,
                    _ => {}
                }
            }
            Ok(Event::Empty(_)) => {
                content_budget.add_xml_element()?;
            }
            Ok(Event::Text(e)) if in_t => {
                let t = e.as_ref();
                if in_rt {
                    rt.push_str(t);
                } else if in_base {
                    base.push_str(t);
                }
            }
            Ok(Event::GeneralRef(e)) if in_t => {
                if let Some(dec) = decode_xml_ref(&e) {
                    if in_rt {
                        rt.push_str(&dec);
                    } else if in_base {
                        base.push_str(&dec);
                    }
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                match local_name(e.name().into_inner()) {
                    b"rt" => in_rt = false,
                    b"rubyBase" => in_base = false,
                    b"t" => in_t = false,
                    _ => {}
                }
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ImportError::Parse(format_bounded_display(part_path, &err))),
            _ => {}
        }
    }
    Ok((collapse_ws(&base), collapse_ws(&rt)))
}

pub(super) fn extract_omath_text(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<String, ImportError> {
    let target_depth = *depth;
    let mut out = String::new();
    let mut in_t = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                if local_name(e.name().into_inner()) == b"t" {
                    in_t = true;
                }
            }
            Ok(Event::Empty(_)) => {
                content_budget.add_xml_element()?;
            }
            Ok(Event::Text(e)) if in_t => {
                out.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(e)) if in_t => {
                if let Some(dec) = decode_xml_ref(&e) {
                    out.push_str(&dec);
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                if local_name(e.name().into_inner()) == b"t" {
                    in_t = false;
                }
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ImportError::Parse(format_bounded_display(part_path, &err))),
            _ => {}
        }
    }
    Ok(collapse_ws(&out))
}

/// Lightweight inline-only paragraph parser used by `notes.rs` for `word/footnotes.xml` and
/// `word/endnotes.xml` (strips leading `w:footnoteRef` / `w:endnoteRef` markers automatically).
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_paragraph_inlines_in_note(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    part_path: &str,
    env: &RunParserEnv<'_>,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
    stats: &mut DocxStats,
) -> Result<Vec<Inline>, ImportError> {
    let para_depth = *depth;
    let mut style_id: Option<String> = None;
    let mut in_p_pr = false;
    let mut in_r = false;
    let mut in_r_pr = false;
    let mut char_style_id: Option<String> = None;
    let mut direct_r_pr = RawRunProps::default();
    let mut in_t = false;
    let mut in_instr = false;
    let mut run_is_note_ref = false;
    let mut run_text = String::new();
    let mut field_stack: Vec<ActiveField> = Vec::new();
    let mut out: Vec<Inline> = Vec::new();

    let flush_note_run = |text: &mut String,
                          style_id: Option<&str>,
                          char_style_id: &Option<String>,
                          direct_r_pr: &RawRunProps,
                          is_ref: bool,
                          out: &mut Vec<Inline>,
                          stats: &mut DocxStats| {
        if is_ref || text.is_empty() {
            text.clear();
            return;
        }
        let resolved_para = env.styles.resolve_paragraph(style_id);
        let eff: Cow<'_, RawRunProps> = if char_style_id.is_none() && direct_r_pr.is_empty() {
            Cow::Borrowed(&resolved_para.p_pr.r_pr)
        } else {
            let mut merged = resolved_para.p_pr.r_pr.clone();
            if let Some(cid) = char_style_id {
                merged.merge_from(env.styles.resolve_character_r_pr(cid));
            }
            merged.merge_from(direct_r_pr);
            Cow::Owned(merged)
        };
        if eff.vanish == Some(true) {
            if !text.trim().is_empty() {
                stats.hidden_text_omitted = stats.hidden_text_omitted.saturating_add(1);
            }
            text.clear();
            return;
        }
        if eff.strike == Some(true) && !text.trim().is_empty() {
            stats.strikethrough_flattened = stats.strikethrough_flattened.saturating_add(1);
        }
        let s = std::mem::take(text);
        let base = match eff.vert_align.unwrap_or(VertAlign::Baseline) {
            VertAlign::Superscript => Inline::Superscript(s),
            VertAlign::Subscript => Inline::Subscript(s),
            VertAlign::Baseline => Inline::Text(s),
        };
        out.push(wrap_inline_style(
            base,
            eff.effective_bold(),
            eff.effective_italic(),
        ));
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if in_p_pr {
                    if matches!(loc, b"pPrChange" | b"rPrChange" | b"sectPrChange") {
                        skip_subtree(reader, depth, part_path, content_budget)?;
                    } else if loc == b"pStyle" {
                        style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    }
                    continue;
                }
                if in_r_pr {
                    if loc == b"rPrChange" {
                        skip_subtree(reader, depth, part_path, content_budget)?;
                    } else if loc == b"rStyle" {
                        char_style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    } else {
                        direct_r_pr.apply_child_tag(&e)?;
                    }
                    continue;
                }
                match loc {
                    b"pPr" if *depth == para_depth + 1 => in_p_pr = true,
                    b"r" => {
                        in_r = true;
                        in_r_pr = false;
                        char_style_id = None;
                        direct_r_pr = RawRunProps::default();
                        run_is_note_ref = false;
                        run_text.clear();
                    }
                    b"rPr" if in_r => in_r_pr = true,
                    b"t" if in_r => in_t = true,
                    b"instrText" if in_r => in_instr = true,
                    b"footnoteRef" | b"endnoteRef" if in_r => run_is_note_ref = true,
                    b"del" | b"moveFrom" => {
                        stats.track_deletions = stats.track_deletions.saturating_add(1);
                        skip_subtree(reader, depth, part_path, content_budget)?;
                    }
                    b"ins" | b"moveTo" => {
                        stats.track_insertions = stats.track_insertions.saturating_add(1);
                    }
                    b"hyperlink" => {
                        if let Some(rid) = attr_value_qualified(&e, Some(b"r"), b"id")?
                            && let Some(rel) = env.rels.by_id.get(&rid)
                            && matches!(rel.target, RelTarget::External(_))
                        {
                            stats.links_stripped = stats.links_stripped.saturating_add(1);
                        }
                    }
                    b"fldSimple" => {
                        let instr = attr_value(&e, b"instr")?.unwrap_or_default();
                        let kind = classify_field_instr(&instr);
                        count_field(kind, stats);
                        if kind == FieldKind::Drop {
                            skip_subtree(reader, depth, part_path, content_budget)?;
                        }
                    }
                    b"fldChar" if in_r => {
                        handle_fld_char(&e, &mut field_stack, stats)?;
                    }
                    b"tab" if in_r && !field_suppresses_output(&field_stack) => {
                        run_text.push(' ');
                    }
                    b"br" | b"cr" if in_r && !field_suppresses_output(&field_stack) => {
                        flush_note_run(
                            &mut run_text,
                            style_id.as_deref(),
                            &char_style_id,
                            &direct_r_pr,
                            run_is_note_ref,
                            &mut out,
                            stats,
                        );
                        out.push(Inline::LineBreak);
                    }
                    b"ruby" if in_r && !field_suppresses_output(&field_stack) => {
                        flush_note_run(
                            &mut run_text,
                            style_id.as_deref(),
                            &char_style_id,
                            &direct_r_pr,
                            run_is_note_ref,
                            &mut out,
                            stats,
                        );
                        let (base, annotation) =
                            parse_ruby(reader, depth, part_path, content_budget)?;
                        if !base.is_empty() && !annotation.is_empty() {
                            out.push(Inline::Ruby { base, annotation });
                        } else if !base.is_empty() {
                            out.push(Inline::Text(base));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if in_p_pr {
                    if loc == b"pStyle" {
                        style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    }
                } else if in_r_pr {
                    if loc == b"rStyle" {
                        char_style_id = attr_value_capped(&e, b"val", MAX_STYLE_ID_BYTES)?;
                    } else {
                        direct_r_pr.apply_child_tag(&e)?;
                    }
                } else if in_r {
                    match loc {
                        b"footnoteRef" | b"endnoteRef" => run_is_note_ref = true,
                        b"fldChar" => handle_fld_char(&e, &mut field_stack, stats)?,
                        b"tab" if !field_suppresses_output(&field_stack) => run_text.push(' '),
                        b"noBreakHyphen" if !field_suppresses_output(&field_stack) => {
                            run_text.push('\u{2011}');
                        }
                        b"br" | b"cr" if !field_suppresses_output(&field_stack) => {
                            flush_note_run(
                                &mut run_text,
                                style_id.as_deref(),
                                &char_style_id,
                                &direct_r_pr,
                                run_is_note_ref,
                                &mut out,
                                stats,
                            );
                            out.push(Inline::LineBreak);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(e)) => {
                let t = e.as_ref();
                if in_instr && field_in_instruction(&field_stack) {
                    if let Some(top) = field_stack.last_mut()
                        && top.instr.len() < MAX_FIELD_INSTR_BYTES
                    {
                        top.instr.push_str(t);
                    }
                } else if in_t && !field_suppresses_output(&field_stack) {
                    run_text.push_str(t);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(dec) = decode_xml_ref(&e)
                    && in_t
                    && !field_suppresses_output(&field_stack)
                {
                    run_text.push_str(&dec);
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                let loc = local_name(e.name().into_inner());
                if in_p_pr && loc == b"pPr" && *depth == para_depth {
                    in_p_pr = false;
                } else if in_r_pr && loc == b"rPr" {
                    in_r_pr = false;
                } else if in_r && loc == b"r" {
                    flush_note_run(
                        &mut run_text,
                        style_id.as_deref(),
                        &char_style_id,
                        &direct_r_pr,
                        run_is_note_ref,
                        &mut out,
                        stats,
                    );
                    in_r = false;
                    in_t = false;
                    in_instr = false;
                } else if loc == b"t" {
                    in_t = false;
                } else if loc == b"instrText" {
                    in_instr = false;
                }
                if *depth < para_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ImportError::Parse(format_bounded_display(part_path, &err))),
            _ => {}
        }
    }

    flush_unterminated_fields(&mut field_stack, stats, part_path, warnings);
    let cleaned = trim_inlines(merge_inlines(out));
    if !cleaned.is_empty() {
        let plain = inlines_plain_text(&cleaned);
        content_budget.add_text_words(&plain)?;
    }
    Ok(cleaned)
}

fn map_word_symbol(font: &str, hex_code: &str) -> Option<char> {
    let raw = u32::from_str_radix(hex_code.trim(), 16).ok()?;
    let byte = if (0xF000..=0xF0FF).contains(&raw) {
        (raw - 0xF000) as u8
    } else if raw <= 0xFF {
        raw as u8
    } else {
        return None;
    };
    let font_low = font.trim().to_ascii_lowercase();
    if font_low == "symbol" {
        return match byte {
            0xB0 => Some('°'),
            0xB1 => Some('±'),
            0xB4 => Some('×'),
            0xB7 => Some('•'),
            0xB8 => Some('÷'),
            0xBC => Some('…'),
            0xBE => Some('—'),
            0xAC => Some('←'),
            0xAD => Some('↑'),
            0xAE => Some('→'),
            0xAF => Some('↓'),
            0xD2 | 0xE2 => Some('®'),
            0xD3 | 0xE3 => Some('©'),
            0xD4 | 0xE4 => Some('™'),
            0x61 => Some('α'),
            0x62 => Some('β'),
            0x67 => Some('γ'),
            0x64 => Some('δ'),
            0x65 => Some('ε'),
            0x6C => Some('λ'),
            0x6D => Some('μ'),
            0x70 => Some('π'),
            0x73 => Some('σ'),
            0x77 => Some('ω'),
            0x44 => Some('Δ'),
            0x53 => Some('Σ'),
            0x57 => Some('Ω'),
            _ => None,
        };
    }
    if font_low.starts_with("wingdings") {
        return match byte {
            0x6C | 0x9F => Some('•'),
            0x75 | 0x76 => Some('❖'),
            0xA7 => Some('▪'),
            0xE0 | 0xE8 => Some('→'),
            0xDF | 0xE7 => Some('←'),
            _ => None,
        };
    }
    None
}

pub(super) fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inl in inlines {
        inl.plain_text(&mut s);
    }
    s
}

/// Extracts plain text while excluding inline footnote bodies (`W4D-01`, `W4D-16`).
pub(super) fn inlines_plain_text_without_footnotes(inlines: &[Inline]) -> String {
    fn walk(inlines: &[Inline], out: &mut String) {
        for inl in inlines {
            match inl {
                Inline::Footnote(_) => {}
                Inline::Emphasis(children) | Inline::Strong(children) => walk(children, out),
                other => other.plain_text(out),
            }
        }
    }
    let mut s = String::new();
    walk(inlines, &mut s);
    s
}

pub(super) fn count_non_footnote_inline_nodes(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|inl| match inl {
            Inline::Footnote(_) => 0,
            Inline::Emphasis(children) | Inline::Strong(children) => {
                1 + count_non_footnote_inline_nodes(children)
            }
            Inline::Text(_)
            | Inline::Superscript(_)
            | Inline::Subscript(_)
            | Inline::Ruby { .. }
            | Inline::LineBreak => 1,
        })
        .sum()
}

pub(super) fn inlines_have_footnotes(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Footnote(_) => true,
        Inline::Emphasis(children) | Inline::Strong(children) => inlines_have_footnotes(children),
        _ => false,
    })
}
