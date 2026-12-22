mod fields;
mod media;
mod paragraph;
mod runs;
mod tables;

use std::collections::{BTreeSet, HashMap};
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, format_bounded_display, short_path,
};
use quire_core::importer::postprocess::{collapse_title_ws, normalize_inlines as trim_inlines};
use quire_core::importer::zip_io::{ZipBudget, ZipIndex};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{AssetStore, Block, Inline, OrderedListStyle, TextAlign};
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::notes::{MAX_NOTE_ID_BYTES, NoteMap};
use crate::numbering::{NumberingTable, NumberingTracker};
use crate::opc::{ContentTypes, RelMap, attr_id, attr_value, local_name, skip_subtree};
use crate::styles::{QuireStyle, StyleSheet, parse_ooxml_bool};

use fields::{ActiveField, flush_unterminated_fields};
use media::CachedMedia;
use paragraph::parse_body_paragraph;
pub(crate) use runs::parse_paragraph_inlines_in_note;
use runs::{
    count_non_footnote_inline_nodes, inlines_plain_text, inlines_plain_text_without_footnotes,
};
use tables::parse_table;

/// Maximum distinct BCP-47 language tags tracked in `DocxStats::lang_counts` (`L8`).
const MAX_DISTINCT_LANGS: usize = 128;

#[derive(Debug, Default)]
pub(crate) struct DocxStats {
    pub(crate) track_insertions: usize,
    pub(crate) track_deletions: usize,
    pub(crate) fields_omitted: usize,
    pub(crate) fields_flattened: usize,
    pub(crate) links_stripped: usize,
    pub(crate) hidden_text_omitted: usize,
    pub(crate) drop_caps_flattened: usize,
    pub(crate) bidi_overrides_flattened: usize,
    pub(crate) text_casing_flattened: usize,
    pub(crate) symbols_omitted: usize,
    pub(crate) text_boxes_dropped: usize,
    pub(crate) shapes_omitted: usize,
    pub(crate) equations_flattened: usize,
    pub(crate) floating_images_inlined: usize,
    pub(crate) unsupported_media_formats: BTreeSet<String>,
    pub(crate) unsupported_media_count: usize,
    pub(crate) corrupt_media_count: usize,
    pub(crate) complex_tables_simplified: usize,
    pub(crate) nested_lists_flattened: usize,
    pub(crate) strikethrough_flattened: usize,
    pub(crate) lang_counts: HashMap<String, usize>,
    pub(crate) rtl_paragraphs: usize,
    pub(crate) ltr_paragraphs: usize,
    pub(crate) sect_bidi: bool,
    pub(crate) sect_vertical_rl: bool,
    /// Whether a section puts the gutter on the right, or `None` when no section says.
    pub(crate) sect_rtl_gutter: Option<bool>,
    pub(crate) dir_rtl_seen: bool,
}

impl DocxStats {
    pub(crate) fn record_lang(&mut self, lang: &str) {
        let trimmed = lang.trim();
        if trimmed.is_empty() || trimmed.len() > 32 {
            return;
        }
        if let Some(count) = self.lang_counts.get_mut(trimmed) {
            *count = count.saturating_add(1);
        } else if self.lang_counts.len() < MAX_DISTINCT_LANGS {
            self.lang_counts.insert(trimmed.to_string(), 1);
        }
    }

    /// One section with the gutter on the right is enough to bind the book there.
    fn record_rtl_gutter(&mut self, on: bool) {
        self.sect_rtl_gutter = Some(on || self.sect_rtl_gutter == Some(true));
    }

    pub(crate) fn dominant_language(&self) -> Option<String> {
        self.lang_counts
            .iter()
            .max_by(|(a_k, a_v), (b_k, b_v)| a_v.cmp(b_v).then_with(|| b_k.cmp(a_k)))
            .map(|(k, _)| k.clone())
    }

    pub(crate) fn is_rtl_document(&self) -> bool {
        if self.sect_bidi {
            return true;
        }
        let total = self.rtl_paragraphs.saturating_add(self.ltr_paragraphs);
        if total > 0 && self.rtl_paragraphs * 2 > total {
            return true;
        }
        self.dir_rtl_seen && self.ltr_paragraphs == 0
    }
}

pub(crate) struct RunParserEnv<'a> {
    pub(crate) styles: &'a StyleSheet,
    pub(crate) rels: &'a RelMap,
}

#[derive(Debug)]
pub(crate) enum ParsedItem {
    Paragraph(ParsedParagraph),
    Table(Block),
    Image(Block),
    SceneBreak,
}

#[derive(Debug)]
pub(crate) struct DocxListInfo {
    pub(crate) num_id: String,
    pub(crate) ilvl: u8,
    /// The number of the paragraph and how it is written, or `None` for a bullet.
    pub(crate) number: Option<(u32, OrderedListStyle)>,
}

#[derive(Debug)]
pub(crate) struct ParsedParagraph {
    pub(crate) inlines: Vec<Inline>,
    pub(crate) plain: String,
    pub(crate) align: Option<TextAlign>,
    pub(crate) align_explicit: bool,
    pub(crate) quire_style: Option<QuireStyle>,
    pub(crate) direct_outline_lvl: Option<u8>,
    pub(crate) heading_level: Option<u8>,
    pub(crate) is_title: bool,
    pub(crate) is_subtitle: bool,
    pub(crate) is_quote: bool,
    /// Preformatted text: consecutive code paragraphs make one block, one line per paragraph.
    pub(crate) is_code: bool,
    pub(crate) list_info: Option<DocxListInfo>,
}

struct PendingDeletedMarkPara {
    inlines: Vec<Inline>,
    images: Vec<Block>,
    align: Option<TextAlign>,
    align_explicit: bool,
    quire_style: Option<QuireStyle>,
    is_quote: bool,
}

pub(crate) struct DocxParseContext<'a, R: Read + std::io::Seek> {
    pub(crate) archive: &'a mut ZipArchive<R>,
    pub(crate) zip_index: &'a ZipIndex,
    pub(crate) content_types: &'a ContentTypes,
    pub(crate) part_path: &'a str,
    pub(crate) rels: &'a RelMap,
    pub(crate) styles: &'a StyleSheet,
    pub(crate) numbering: &'a NumberingTable,
    pub(crate) footnotes: &'a NoteMap,
    pub(crate) endnotes: &'a NoteMap,
    pub(crate) zip_budget: &'a mut ZipBudget,
    pub(crate) content_budget: &'a mut ImportContentBudget,
    pub(crate) warnings: &'a mut ImportWarningLog,
    pub(crate) assets: &'a mut AssetStore,
    pub(crate) stats: &'a mut DocxStats,
    media_cache: HashMap<String, CachedMedia>,
    numbering_tracker: NumberingTracker,
    field_stack: Vec<ActiveField>,
    pending_drop_cap: Option<Vec<Inline>>,
    pending_deleted_mark_para: Option<PendingDeletedMarkPara>,
}

impl<'a, R: Read + std::io::Seek> DocxParseContext<'a, R> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        archive: &'a mut ZipArchive<R>,
        zip_index: &'a ZipIndex,
        content_types: &'a ContentTypes,
        part_path: &'a str,
        rels: &'a RelMap,
        styles: &'a StyleSheet,
        numbering: &'a NumberingTable,
        footnotes: &'a NoteMap,
        endnotes: &'a NoteMap,
        zip_budget: &'a mut ZipBudget,
        content_budget: &'a mut ImportContentBudget,
        warnings: &'a mut ImportWarningLog,
        assets: &'a mut AssetStore,
        stats: &'a mut DocxStats,
    ) -> Self {
        Self {
            archive,
            zip_index,
            content_types,
            part_path,
            rels,
            styles,
            numbering,
            footnotes,
            endnotes,
            zip_budget,
            content_budget,
            warnings,
            assets,
            stats,
            media_cache: HashMap::new(),
            numbering_tracker: NumberingTracker::default(),
            field_stack: Vec::new(),
            pending_drop_cap: None,
            pending_deleted_mark_para: None,
        }
    }

    /// The text of the note that the reference `e` names, or `None` with a warning when it names
    /// none.
    fn resolve_note_ref(
        &mut self,
        is_endnote: bool,
        e: &BytesStart<'_>,
    ) -> Result<Option<Vec<Inline>>, ImportError> {
        // No note has an empty ID.
        let id = attr_id(e, b"id", MAX_NOTE_ID_BYTES)?.unwrap_or_default();
        if matches!(id.as_str(), "-1" | "0") {
            return Ok(None);
        }
        let map = if is_endnote {
            self.endnotes
        } else {
            self.footnotes
        };
        if let Some(note) = map.get(&id) {
            self.content_budget.add_inlines(1 + note.inline_count)?;
            self.content_budget.add_words(note.word_count)?;
            self.content_budget.add_text_bytes(note.text_bytes)?;
            Ok(Some(note.inlines.clone()))
        } else {
            let path_s = short_path(self.part_path).into_owned();
            let kind = if is_endnote { "endnote" } else { "footnote" };
            let name = if id.is_empty() {
                id
            } else {
                format!(" '{id}'")
            };
            self.warnings.push_structured_with(|| {
                StructuredWarning::general(format!(
                    "{path_s}: unresolved {kind} reference{name} was omitted"
                ))
            });
            Ok(None)
        }
    }
}

/// Streams `word/document.xml` into an ordered list of [`ParsedItem`]s.
pub(crate) fn parse_document_body<R: Read + std::io::Seek>(
    xml: &str,
    ctx: &mut DocxParseContext<'_, R>,
) -> Result<Vec<ParsedItem>, ImportError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut items: Vec<ParsedItem> = Vec::new();
    let mut depth = 0usize;
    let mut in_body = false;
    let mut alt_stack: Vec<AltContentFrame> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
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
                if !in_body {
                    if loc == b"body" {
                        in_body = true;
                    }
                    continue;
                }
                match loc {
                    b"p" => {
                        parse_body_paragraph(&mut reader, &mut depth, ctx, &mut items)?;
                    }
                    b"tbl" => {
                        flush_pending_deleted_mark_para(ctx, &mut items)?;
                        flush_pending_drop_cap(ctx, &mut items);
                        let mut tbl_images = Vec::new();
                        if let Some(tbl) =
                            parse_table(&mut reader, &mut depth, ctx, &mut tbl_images)?
                        {
                            items.push(ParsedItem::Table(tbl));
                        }
                        for img in tbl_images {
                            ctx.content_budget.add_blocks(1)?;
                            items.push(ParsedItem::Image(img));
                        }
                    }
                    b"AlternateContent" => {
                        alt_stack.push(AltContentFrame {
                            in_choice: false,
                            choice_start_images: items.len(),
                            choice_start_inlines: items.len(),
                            choice_start_handled: handled_alt_counter(ctx.stats),
                            choice_yielded: false,
                        });
                    }
                    b"Choice" => {
                        if let Some(frame) = alt_stack.last_mut() {
                            frame.in_choice = true;
                            frame.choice_start_images = items.len();
                            frame.choice_start_inlines = items.len();
                            frame.choice_start_handled = handled_alt_counter(ctx.stats);
                        }
                    }
                    b"Fallback" if alt_stack.last().is_some_and(|f| f.choice_yielded) => {
                        skip_subtree(&mut reader, &mut depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"del" | b"moveFrom" => {
                        ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                        skip_subtree(&mut reader, &mut depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"ins" | b"moveTo" => {
                        ctx.stats.track_insertions = ctx.stats.track_insertions.saturating_add(1);
                    }
                    b"sectPr" => {
                        parse_sect_pr(
                            &mut reader,
                            &mut depth,
                            ctx.part_path,
                            ctx.content_budget,
                            ctx.stats,
                        )?;
                    }
                    // Transparent block-level wrappers: `w:sdt`, `w:sdtContent`, `w:customXml`, `w:smartTag`.
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                if in_body
                    && local_name(e.name().into_inner()) == b"bidi"
                    && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref())
                {
                    ctx.stats.sect_bidi = true;
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                if in_body {
                    match local_name(e.name().into_inner()) {
                        b"body" => in_body = false,
                        b"Choice" => {
                            if let Some(frame) = alt_stack.last_mut() {
                                frame.in_choice = false;
                                if items.len() > frame.choice_start_inlines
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

    flush_unterminated_fields(&mut ctx.field_stack, ctx.stats, ctx.part_path, ctx.warnings);
    flush_pending_deleted_mark_para(ctx, &mut items)?;
    flush_pending_drop_cap(ctx, &mut items);
    Ok(items)
}

fn flush_pending_deleted_mark_para<R: Read + std::io::Seek>(
    ctx: &mut DocxParseContext<'_, R>,
    items: &mut Vec<ParsedItem>,
) -> Result<(), ImportError> {
    let Some(pending) = ctx.pending_deleted_mark_para.take() else {
        return Ok(());
    };
    let inlines = trim_inlines(merge_inlines(pending.inlines));
    let plain = collapse_title_ws(&inlines_plain_text_without_footnotes(&inlines));
    if !inlines.is_empty() {
        ctx.content_budget.add_blocks(1)?;
        ctx.content_budget
            .add_inlines(count_non_footnote_inline_nodes(&inlines))?;
        if !plain.is_empty() {
            ctx.content_budget.add_text_words(&plain)?;
        }
        items.push(ParsedItem::Paragraph(ParsedParagraph {
            inlines,
            plain,
            align: pending.align,
            align_explicit: pending.align_explicit,
            quire_style: pending.quire_style,
            direct_outline_lvl: None,
            heading_level: None,
            is_title: false,
            is_subtitle: false,
            is_quote: pending.is_quote,
            is_code: false,
            list_info: None,
        }));
    }
    for img in pending.images {
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::Image(img));
    }
    Ok(())
}

fn flush_pending_drop_cap<R: Read + std::io::Seek>(
    ctx: &mut DocxParseContext<'_, R>,
    items: &mut Vec<ParsedItem>,
) {
    if let Some(inlines) = ctx.pending_drop_cap.take() {
        ctx.stats.drop_caps_flattened = ctx.stats.drop_caps_flattened.saturating_add(1);
        let cleaned = trim_inlines(merge_inlines(inlines));
        if !cleaned.is_empty() {
            let plain = inlines_plain_text(&cleaned);
            items.push(ParsedItem::Paragraph(ParsedParagraph {
                inlines: cleaned,
                plain,
                align: None,
                align_explicit: false,
                quire_style: None,
                direct_outline_lvl: None,
                heading_level: None,
                is_title: false,
                is_subtitle: false,
                is_quote: false,
                is_code: false,
                list_info: None,
            }));
        }
    }
}

fn is_vertical_rl_text_direction(val: &str) -> bool {
    val.eq_ignore_ascii_case("tbRl")
        || val.eq_ignore_ascii_case("tbRlV")
        || val.eq_ignore_ascii_case("rl")
        || val.eq_ignore_ascii_case("rlV")
}

fn parse_sect_pr(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
    stats: &mut DocxStats,
) -> Result<(), ImportError> {
    let target_depth = *depth;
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
                if loc == b"sectPrChange" {
                    skip_subtree(reader, depth, part_path, content_budget)?;
                } else if loc == b"bidi" && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()) {
                    stats.sect_bidi = true;
                } else if loc == b"rtlGutter" {
                    stats.record_rtl_gutter(parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()));
                } else if loc == b"textDirection"
                    && attr_value(&e, b"val")?
                        .as_deref()
                        .is_some_and(is_vertical_rl_text_direction)
                {
                    stats.sect_vertical_rl = true;
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if loc == b"bidi" && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()) {
                    stats.sect_bidi = true;
                } else if loc == b"rtlGutter" {
                    stats.record_rtl_gutter(parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()));
                } else if loc == b"textDirection"
                    && attr_value(&e, b"val")?
                        .as_deref()
                        .is_some_and(is_vertical_rl_text_direction)
                {
                    stats.sect_vertical_rl = true;
                }
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ImportError::Parse(format_bounded_display(part_path, &err))),
            _ => {}
        }
    }
    Ok(())
}

struct AltContentFrame {
    in_choice: bool,
    choice_start_images: usize,
    choice_start_inlines: usize,
    choice_start_handled: usize,
    choice_yielded: bool,
}

fn handled_alt_counter(stats: &DocxStats) -> usize {
    stats
        .text_boxes_dropped
        .saturating_add(stats.shapes_omitted)
        .saturating_add(stats.unsupported_media_count)
        .saturating_add(stats.corrupt_media_count)
        .saturating_add(stats.equations_flattened)
}
