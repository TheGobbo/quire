use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::images::{
    MAX_IMAGE_ASSET_BYTES, sanitize_mime_type, validate_image_intrinsic_dims,
};
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, format_bounded_display, short_path,
};
use quire_core::importer::postprocess::{
    collapse_ws, is_text_scene_break, normalize_inlines as trim_inlines, strip_leading_list_bullet,
};
use quire_core::importer::zip_io::{ZipBudget, ZipIndex, guess_mime, read_zip_into};
use quire_core::model::{AssetId, AssetStore, Block, Inline, TextAlign};
use quire_core::policy::{MAX_NESTING_DEPTH, MAX_TABLE_COLUMNS};

use crate::notes::NoteMap;
use crate::numbering::{HeadingNumberingTracker, NumberingTable};
use crate::opc::{
    ContentTypes, RelMap, RelTarget, attr_value, attr_value_capped, attr_value_qualified,
    decode_xml_ref, local_name, skip_subtree,
};
use crate::styles::{
    MAX_STYLE_ID_BYTES, QuireStyle, RawParagraphProps, RawRunProps, StyleSheet, VertAlign,
    apply_p_pr_tag, parse_ooxml_bool,
};

const MAX_FIELD_INSTR_BYTES: usize = 256;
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
    pub(crate) sect_rtl_gutter: bool,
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

#[derive(Debug, Clone)]
pub(crate) struct DocxListInfo {
    pub(crate) num_id: String,
    pub(crate) ilvl: u8,
    pub(crate) ordered: bool,
    pub(crate) initial_start: u32,
    pub(crate) list_style: Option<quire_core::model::OrderedListStyle>,
    /// Exclusive upper bound on ancestor `ilvl` values that restart this level (`0` = never).
    pub(crate) restart_threshold: u8,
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
    pub(crate) list_info: Option<DocxListInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Drop,
    Hyperlink,
    Flatten,
}

#[derive(Debug)]
struct ActiveField {
    in_result: bool,
    instr: String,
    kind: Option<FieldKind>,
    counted: bool,
}

fn classify_field_instr(instr: &str) -> FieldKind {
    let trimmed = instr.trim();
    let keyword = trimmed
        .split(|c: char| c.is_ascii_whitespace() || c == '"' || c == '\\')
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_ascii_uppercase();
    match keyword.as_str() {
        "TOC" | "PAGE" | "NUMPAGES" | "PAGEREF" | "INDEX" | "TC" | "XE" => FieldKind::Drop,
        "HYPERLINK" => FieldKind::Hyperlink,
        _ => FieldKind::Flatten,
    }
}

fn field_suppresses_output(stack: &[ActiveField]) -> bool {
    stack
        .iter()
        .any(|f| !f.in_result || f.kind == Some(FieldKind::Drop))
}

fn field_in_instruction(stack: &[ActiveField]) -> bool {
    stack.last().is_some_and(|f| !f.in_result)
}

fn count_field(kind: FieldKind, stats: &mut DocxStats) {
    match kind {
        FieldKind::Drop => stats.fields_omitted = stats.fields_omitted.saturating_add(1),
        FieldKind::Hyperlink => stats.links_stripped = stats.links_stripped.saturating_add(1),
        FieldKind::Flatten => stats.fields_flattened = stats.fields_flattened.saturating_add(1),
    }
}

fn flush_unterminated_fields(
    stack: &mut Vec<ActiveField>,
    stats: &mut DocxStats,
    part_path: &str,
    warnings: &mut ImportWarningLog,
) {
    if stack.is_empty() {
        return;
    }
    let had_suppressing = field_suppresses_output(stack);
    let mut incremented_omitted = false;
    while let Some(top) = stack.pop() {
        if !top.counted {
            let kind = if !top.in_result {
                FieldKind::Drop
            } else {
                top.kind.unwrap_or_else(|| classify_field_instr(&top.instr))
            };
            if kind == FieldKind::Drop {
                incremented_omitted = true;
            }
            count_field(kind, stats);
        }
    }
    if had_suppressing {
        if !incremented_omitted && stats.fields_omitted == 0 {
            stats.fields_omitted = stats.fields_omitted.saturating_add(1);
        }
        warnings.push_summary(format!(
            "{}: unterminated Word field reached end of document; trailing suppressed content was omitted",
            short_path(part_path)
        ));
    }
}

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
    // are not treated as already prefixed (`W4D-18`).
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

enum CachedMedia {
    Loaded(AssetId),
    Unsupported(String),
    Corrupt,
    Missing,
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
    heading_tracker: HeadingNumberingTracker,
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
            heading_tracker: HeadingNumberingTracker::default(),
            field_stack: Vec::new(),
            pending_drop_cap: None,
            pending_deleted_mark_para: None,
        }
    }

    fn resolve_image_rel(
        &mut self,
        rel_id: &str,
        alt: String,
        is_floating: bool,
    ) -> Result<Option<Block>, ImportError> {
        self.resolve_image_rel_with_warnings(rel_id, alt, is_floating, true)
    }

    fn resolve_image_rel_with_warnings(
        &mut self,
        rel_id: &str,
        alt: String,
        is_floating: bool,
        emit_warnings: bool,
    ) -> Result<Option<Block>, ImportError> {
        let Some(rel) = self.rels.by_id.get(rel_id) else {
            return Ok(None);
        };
        let target_path = match &rel.target {
            RelTarget::External(url) => {
                if emit_warnings {
                    let path_s = short_path(self.part_path).into_owned();
                    let url_s = short_path(url).into_owned();
                    self.warnings.push_structured_with(|| {
                        StructuredWarning::import_remote_image_omitted(path_s, url_s)
                    });
                }
                return Ok(None);
            }
            RelTarget::Internal(raw) => match self.rels.resolve_internal_target(raw) {
                Ok(path) => path,
                Err(_) => {
                    if emit_warnings {
                        let path_s = short_path(self.part_path).into_owned();
                        let clean_raw: String =
                            raw.chars().filter(|c| !c.is_control()).take(160).collect();
                        let raw_s = if clean_raw.is_empty() {
                            rel_id.to_string()
                        } else {
                            short_path(&clean_raw).into_owned()
                        };
                        let low = raw_s.to_ascii_lowercase();
                        if low.starts_with("http://") || low.starts_with("https://") {
                            self.warnings.push_structured_with(|| {
                                StructuredWarning::import_remote_image_omitted(path_s, raw_s)
                            });
                        } else {
                            self.warnings.push_structured_with(|| {
                                StructuredWarning::import_missing_image(path_s, raw_s, false)
                            });
                        }
                    }
                    return Ok(None);
                }
            },
        };

        if let Some(cached) = self.media_cache.get(&target_path) {
            return match cached {
                CachedMedia::Loaded(aid) => {
                    if is_floating {
                        self.stats.floating_images_inlined =
                            self.stats.floating_images_inlined.saturating_add(1);
                    }
                    Ok(Some(Block::Image {
                        asset_id: aid.clone(),
                        alt,
                        caption: None,
                    }))
                }
                CachedMedia::Unsupported(fmt) => {
                    if emit_warnings {
                        self.stats.unsupported_media_formats.insert(fmt.clone());
                        self.stats.unsupported_media_count =
                            self.stats.unsupported_media_count.saturating_add(1);
                    }
                    Ok(None)
                }
                CachedMedia::Corrupt => Ok(None),
                CachedMedia::Missing => Ok(None),
            };
        }

        if self.zip_index.resolve(&target_path).is_none() {
            self.media_cache
                .insert(target_path.clone(), CachedMedia::Missing);
            if emit_warnings {
                let path_s = short_path(self.part_path).into_owned();
                let img_s = short_path(&target_path).into_owned();
                self.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(path_s, img_s, false)
                });
            }
            return Ok(None);
        }

        let mut raw = Vec::new();
        read_zip_into(
            self.archive,
            self.zip_index,
            &target_path,
            &mut raw,
            self.zip_budget,
        )?;
        let hint = self
            .content_types
            .mime_for(&target_path)
            .unwrap_or_else(|| guess_mime(&target_path));
        let clean_mime = sanitize_mime_type(hint, &raw);
        let guessed_mime = guess_mime(&target_path);
        let is_supported_mime = matches!(
            clean_mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"
        );
        let has_supported_hint = is_supported_mime
            || matches!(
                guessed_mime,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"
            );

        if raw.len() > MAX_IMAGE_ASSET_BYTES {
            if has_supported_hint {
                if emit_warnings {
                    let path_s = short_path(self.part_path).into_owned();
                    let img_s = short_path(&target_path).into_owned();
                    self.warnings.push_with(|| {
                        format!(
                            "{path_s}: unreadable image '{img_s}' exceeds maximum size of {MAX_IMAGE_ASSET_BYTES} bytes and was omitted"
                        )
                    });
                    self.stats.corrupt_media_count =
                        self.stats.corrupt_media_count.saturating_add(1);
                }
                self.media_cache.insert(target_path, CachedMedia::Corrupt);
            } else {
                let fmt = unsupported_format_label(&target_path, Some(hint));
                if emit_warnings {
                    self.stats.unsupported_media_formats.insert(fmt.clone());
                    self.stats.unsupported_media_count =
                        self.stats.unsupported_media_count.saturating_add(1);
                }
                self.media_cache
                    .insert(target_path, CachedMedia::Unsupported(fmt));
            }
            return Ok(None);
        }

        if is_supported_mime {
            match validate_image_intrinsic_dims(&clean_mime, &raw) {
                Ok(dims) => {
                    let aid = self.assets.insert_with_dims(
                        target_path.clone(),
                        clean_mime,
                        raw,
                        Ok(dims),
                    );
                    self.media_cache
                        .insert(target_path, CachedMedia::Loaded(aid.clone()));
                    if is_floating {
                        self.stats.floating_images_inlined =
                            self.stats.floating_images_inlined.saturating_add(1);
                    }
                    return Ok(Some(Block::Image {
                        asset_id: aid,
                        alt,
                        caption: None,
                    }));
                }
                Err(reason) => {
                    if emit_warnings {
                        let path_s = short_path(self.part_path).into_owned();
                        let img_s = short_path(&target_path).into_owned();
                        self.warnings.push_with(|| {
                            format!(
                                "{path_s}: corrupt or unreadable image '{img_s}' ({reason}) was omitted"
                            )
                        });
                        self.stats.corrupt_media_count =
                            self.stats.corrupt_media_count.saturating_add(1);
                    }
                    self.media_cache.insert(target_path, CachedMedia::Corrupt);
                    return Ok(None);
                }
            }
        }

        if has_supported_hint {
            if emit_warnings {
                let path_s = short_path(self.part_path).into_owned();
                let img_s = short_path(&target_path).into_owned();
                self.warnings.push_with(|| {
                    format!("{path_s}: corrupt or unreadable image '{img_s}' was omitted")
                });
                self.stats.corrupt_media_count = self.stats.corrupt_media_count.saturating_add(1);
            }
            self.media_cache.insert(target_path, CachedMedia::Corrupt);
            return Ok(None);
        }

        let fmt = unsupported_format_label(&target_path, Some(hint));
        if emit_warnings {
            self.stats.unsupported_media_formats.insert(fmt.clone());
            self.stats.unsupported_media_count =
                self.stats.unsupported_media_count.saturating_add(1);
        }
        self.media_cache
            .insert(target_path, CachedMedia::Unsupported(fmt));
        Ok(None)
    }

    fn resolve_note_ref(
        &mut self,
        is_endnote: bool,
        id: &str,
    ) -> Result<Option<Vec<Inline>>, ImportError> {
        if id.is_empty() || matches!(id, "-1" | "0") {
            return Ok(None);
        }
        let map = if is_endnote {
            self.endnotes
        } else {
            self.footnotes
        };
        if let Some(note) = map.get(id) {
            self.content_budget.add_inlines(1 + note.inline_count)?;
            self.content_budget.add_words(note.word_count)?;
            self.content_budget.add_text_bytes(note.text_bytes)?;
            Ok(Some(note.inlines.clone()))
        } else {
            let path_s = short_path(self.part_path).into_owned();
            let id_s = short_path(id).into_owned();
            let kind = if is_endnote { "endnote" } else { "footnote" };
            self.warnings.push_with(|| {
                format!("{path_s}: unresolved {kind} reference '{id_s}' was omitted")
            });
            Ok(None)
        }
    }
}

fn unsupported_format_label(path: &str, mime: Option<&str>) -> String {
    if let Some((_, ext)) = path.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 8
    {
        return ext.to_ascii_uppercase();
    }
    if let Some(m) = mime {
        let lower = m.to_ascii_lowercase();
        if lower.contains("emf") {
            return "EMF".to_string();
        }
        if lower.contains("wmf") {
            return "WMF".to_string();
        }
        if lower.contains("tiff") {
            return "TIFF".to_string();
        }
        if lower.contains("bmp") {
            return "BMP".to_string();
        }
    }
    "MEDIA".to_string()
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
    let plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                    )));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if loc == b"sectPrChange" {
                    skip_subtree(reader, depth, part_path, content_budget)?;
                } else if loc == b"bidi" && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()) {
                    stats.sect_bidi = true;
                } else if loc == b"rtlGutter"
                    && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref())
                {
                    stats.sect_rtl_gutter = true;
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                    )));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if loc == b"bidi" && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref()) {
                    stats.sect_bidi = true;
                } else if loc == b"rtlGutter"
                    && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref())
                {
                    stats.sect_rtl_gutter = true;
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

#[derive(Default)]
struct ParsedParaRaw {
    style_id: Option<String>,
    direct_p_pr: RawParagraphProps,
    is_drop_cap: bool,
    has_vml_hr: bool,
    has_page_or_column_break: bool,
    para_mark_deleted: bool,
    inlines: Vec<Inline>,
    images: Vec<Block>,
}

fn parse_body_paragraph<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    items: &mut Vec<ParsedItem>,
) -> Result<(), ImportError> {
    let started_suppressed = field_suppresses_output(&ctx.field_stack);
    let mut raw = parse_raw_paragraph(reader, depth, ctx)?;
    if (started_suppressed || field_suppresses_output(&ctx.field_stack))
        && raw.inlines.is_empty()
        && raw.images.is_empty()
    {
        return Ok(());
    }

    let resolved = ctx.styles.resolve_paragraph(raw.style_id.as_deref());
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
    if matches!(quire_style, Some(QuireStyle::SceneBreak)) && raw.images.is_empty() {
        flush_pending_deleted_mark_para(ctx, items)?;
        flush_pending_drop_cap(ctx, items);
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::SceneBreak);
        return Ok(());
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
            // Direct `<w:jc>` overrides `QuireAlign*` style alignment so user edits in Word stick (`W4E-21`).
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
            // justified `Normal`) are default alignment, not explicit author overrides (`W4E-07`).
            let cleaned = if raw.direct_p_pr.jc.is_none()
                && (is_structural_heading || resolved.is_quote)
                && a == Some(start_edge)
            {
                None
            } else {
                a
            };
            (cleaned, false)
        }
    };

    let active_num_id = eff_p_pr
        .num_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "0");
    let ilvl = eff_p_pr.ilvl.unwrap_or(0);
    let is_list = !is_structural_heading && active_num_id.is_some();
    let is_quote = !is_structural_heading
        && !is_list
        && (resolved.is_quote
            || (eff_p_pr.ind_left.unwrap_or(0) >= 540
                && (eff_p_pr.ind_right.unwrap_or(0) >= 360
                    || eff_p_pr.has_left_border == Some(true))));

    // Tracked deletion of paragraph mark (`<w:pPr><w:rPr><w:del/>`, P5-17): join this plain
    // paragraph with the immediately following plain paragraph while preserving inter-paragraph spaces.
    let is_mergeable_plain_para = !is_structural_heading
        && !is_list
        && !resolved.is_title
        && !resolved.is_subtitle
        && !resolved.is_caption
        && !raw.is_drop_cap
        && !(raw.inlines.is_empty() && raw.images.is_empty());

    let mut effective_align = align;
    let mut effective_align_explicit = align_explicit;
    let mut effective_quire_style = quire_style;
    let mut effective_is_quote = is_quote;

    if is_mergeable_plain_para {
        if let Some(mut pending) = ctx.pending_deleted_mark_para.take() {
            pending.inlines.extend(std::mem::take(&mut raw.inlines));
            pending.images.extend(std::mem::take(&mut raw.images));
            if raw.para_mark_deleted {
                ctx.pending_deleted_mark_para = Some(pending);
                return Ok(());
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
            return Ok(());
        }
    } else if !(raw.inlines.is_empty() && raw.images.is_empty() && raw.para_mark_deleted) {
        flush_pending_deleted_mark_para(ctx, items)?;
    }

    let mut inlines = trim_inlines(merge_inlines(raw.inlines));
    if raw.has_page_or_column_break {
        while matches!(inlines.first(), Some(Inline::LineBreak)) {
            inlines.remove(0);
        }
        while matches!(inlines.last(), Some(Inline::LineBreak)) {
            inlines.pop();
        }
        inlines = trim_inlines(inlines);
    }
    let mut plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));

    // Handle auto-numbered headings (`w:numPr` on heading paragraph or inherited from heading style).
    if is_structural_heading
        && let Some(num_id) = active_num_id
        && let Some(prefix) =
            ctx.heading_tracker
                .next_prefix(ctx.numbering, num_id, ilvl, plain.is_empty())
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
            plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));
        }
    }

    // Drop-cap frame paragraph: hold and merge onto the immediately following prose paragraph.
    if raw.is_drop_cap && !inlines.is_empty() && raw.images.is_empty() && !is_structural_heading {
        flush_pending_drop_cap(ctx, items);
        ctx.pending_drop_cap = Some(inlines);
        return Ok(());
    }

    // Horizontal-rule scene break (`w:pBdr/w:bottom` or `w:pBdr/w:top` or `<v:rect o:hr="t"/>`) on empty paragraph.
    if inlines.is_empty() && raw.images.is_empty() {
        if raw.has_vml_hr || eff_p_pr.has_horiz_border == Some(true) {
            flush_pending_deleted_mark_para(ctx, items)?;
            flush_pending_drop_cap(ctx, items);
            ctx.content_budget.add_blocks(1)?;
            items.push(ParsedItem::SceneBreak);
            return Ok(());
        }
        // Keep empty top-level headings (`Heading 1` / `Heading 2`) as candidate chapter
        // boundaries (`R4-07`, `F2`) unless their paragraph mark was tracked-deleted; `tree.rs`
        // prunes stray blank headings when titled chapters exist at that level.
        if !matches!(heading_level, Some(1 | 2)) || raw.para_mark_deleted {
            return Ok(());
        }
    }

    // Images-only paragraph (no text): emit `Block::Image`s cleanly so following `Caption` attaches.
    if inlines.is_empty() && !raw.images.is_empty() {
        flush_pending_drop_cap(ctx, items);
        for img in raw.images {
            ctx.content_budget.add_blocks(1)?;
            items.push(ParsedItem::Image(img));
        }
        return Ok(());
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
            *caption = Some(collapse_ws(&inlines_plain_text(&inlines)));
            return Ok(());
        }
    }

    // Merge held drop-cap frame runs onto the start of this regular prose paragraph.
    let can_accept_drop_cap =
        !is_structural_heading && !is_list && !resolved.is_title && !resolved.is_subtitle;
    if can_accept_drop_cap && let Some(mut dc) = ctx.pending_drop_cap.take() {
        ctx.stats.drop_caps_flattened = ctx.stats.drop_caps_flattened.saturating_add(1);
        dc.extend(inlines);
        inlines = trim_inlines(merge_inlines(dc));
        plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));
    } else if ctx.pending_drop_cap.is_some() {
        flush_pending_drop_cap(ctx, items);
    }

    // Standalone typographic scene-break paragraph (e.g. `* * *`, `***`).
    if !is_structural_heading
        && !is_list
        && !effective_is_quote
        && !resolved.is_title
        && !resolved.is_subtitle
        && !resolved.is_caption
        && !matches!(effective_quire_style, Some(QuireStyle::LiteralParagraph))
        && raw.images.is_empty()
        && !inlines_have_footnotes(&inlines)
        && is_text_scene_break(&plain)
    {
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::SceneBreak);
        return Ok(());
    }

    // Track paragraph bidi counts on body prose for RTL document detection.
    if !is_structural_heading && !plain.is_empty() {
        if is_bidi {
            ctx.stats.rtl_paragraphs = ctx.stats.rtl_paragraphs.saturating_add(1);
        } else {
            ctx.stats.ltr_paragraphs = ctx.stats.ltr_paragraphs.saturating_add(1);
        }
    }

    let list_info = if is_list {
        let num_id = active_num_id.unwrap().to_string();
        if ilvl > 0 {
            ctx.stats.nested_lists_flattened = ctx.stats.nested_lists_flattened.saturating_add(1);
        }
        if !matches!(effective_quire_style, Some(QuireStyle::LiteralListItem)) {
            strip_leading_list_bullet(&mut inlines);
        }
        plain = collapse_ws(&inlines_plain_text_without_footnotes(&inlines));
        let (ordered, initial_start, list_style, restart_threshold) =
            ctx.numbering.list_level_spec(&num_id, ilvl);
        Some(DocxListInfo {
            num_id,
            ilvl,
            ordered,
            initial_start,
            list_style,
            restart_threshold,
        })
    } else {
        None
    };

    ctx.content_budget.add_blocks(1)?;
    // Footnote references are already billed pre-clone in `parse_run` (`W4D-01`); bill only
    // non-footnote inlines and text here so budget counts stay exact without double-charging.
    ctx.content_budget
        .add_inlines(count_non_footnote_inline_nodes(&inlines))?;
    if !plain.is_empty() {
        ctx.content_budget.add_text_words(&plain)?;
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
        list_info,
    }));

    for img in raw.images {
        ctx.content_budget.add_blocks(1)?;
        items.push(ParsedItem::Image(img));
    }
    Ok(())
}

fn parse_raw_paragraph<R: Read + std::io::Seek>(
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
    let mut alt_stack: Vec<AltContentFrame> = Vec::new();
    let styles = ctx.styles;
    let mut cached_para_r_pr: Option<Cow<'_, RawRunProps>> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
                        let base_r_pr = cached_para_r_pr.get_or_insert_with(|| {
                            let r = styles.resolve_paragraph(out.style_id.as_deref());
                            let is_heading_style = r.heading_name_level.is_some()
                                || r.p_pr.outline_lvl.is_some_and(|v| v <= 8)
                                || matches!(
                                    r.quire_style,
                                    Some(
                                        QuireStyle::Container(_)
                                            | QuireStyle::Leaf(_)
                                            | QuireStyle::Subheading(_)
                                    )
                                );
                            if is_heading_style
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
                            }
                        });
                        parse_run(
                            reader,
                            depth,
                            ctx,
                            base_r_pr.as_ref(),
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
                        if let Some(rid) = attr_value_qualified(&e, Some(b"r"), b"id")?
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
                    b"AlternateContent" => {
                        alt_stack.push(AltContentFrame {
                            in_choice: false,
                            choice_start_images: out.images.len(),
                            choice_start_inlines: out.inlines.len(),
                            choice_start_handled: handled_alt_counter(ctx.stats),
                            choice_yielded: false,
                        });
                    }
                    b"Choice" => {
                        if let Some(frame) = alt_stack.last_mut() {
                            frame.in_choice = true;
                            frame.choice_start_images = out.images.len();
                            frame.choice_start_inlines = out.inlines.len();
                            frame.choice_start_handled = handled_alt_counter(ctx.stats);
                        }
                    }
                    b"Fallback" if alt_stack.last().is_some_and(|f| f.choice_yielded) => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    // Transparent wrappers (`w:sdt`, `w:sdtContent`, `w:smartTag`, `w:customXml`, etc.)
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
                        }
                        _ => {}
                    }
                } else {
                    match loc {
                        b"Choice" => {
                            if let Some(frame) = alt_stack.last_mut() {
                                frame.in_choice = false;
                                if out.images.len() > frame.choice_start_images
                                    || out.inlines.len() > frame.choice_start_inlines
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

fn apply_para_prop_tag(
    e: &BytesStart<'_>,
    in_num_pr: bool,
    in_p_bdr: bool,
    out: &mut ParsedParaRaw,
) -> Result<(), ImportError> {
    match local_name(e.name().into_inner()) {
        b"pStyle" => {
            if let Some(v) = attr_value_capped(e, b"val", MAX_STYLE_ID_BYTES)?
                && !v.is_empty()
            {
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
        _ => apply_p_pr_tag(e, in_num_pr, in_p_bdr, &mut out.direct_p_pr)?,
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn parse_run<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    base_r_pr: &RawRunProps,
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
                            raw_pieces.push(RunPiece::Text(" ".to_string()));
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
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
                            raw_pieces.push(RunPiece::Text(" ".to_string()));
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

fn handle_fld_char(
    e: &BytesStart<'_>,
    stack: &mut Vec<ActiveField>,
    stats: &mut DocxStats,
) -> Result<(), ImportError> {
    let ty = attr_value(e, b"fldCharType")?.unwrap_or_default();
    match ty.as_str() {
        "begin" => {
            if stack.len() < 32 {
                stack.push(ActiveField {
                    in_result: false,
                    instr: String::new(),
                    kind: None,
                    counted: false,
                });
            }
        }
        "separate" => {
            if let Some(top) = stack.last_mut() {
                let kind = classify_field_instr(&top.instr);
                top.kind = Some(kind);
                top.in_result = true;
                if !top.counted {
                    top.counted = true;
                    count_field(kind, stats);
                }
            }
        }
        "end" => {
            if let Some(top) = stack.pop()
                && !top.counted
                && !top.instr.trim().is_empty()
            {
                count_field(classify_field_instr(&top.instr), stats);
            }
        }
        _ => {}
    }
    Ok(())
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                    )));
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

fn parse_drawing<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<(), ImportError> {
    let target_depth = *depth;
    let mut is_floating = false;
    let mut alt_text = String::new();
    let mut has_textbox = false;
    let mut has_shape_or_chart = false;
    let mut found_blip_rel: Option<(String, bool)> = None; // (rId, is_link)
    let mut found_svg_blip_rel: Option<(String, bool)> = None; // (rId, is_link)

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_drawing_tag(
                    &e,
                    &mut is_floating,
                    &mut alt_text,
                    &mut has_textbox,
                    &mut has_shape_or_chart,
                    &mut found_blip_rel,
                    &mut found_svg_blip_rel,
                )?;
                if local_name(e.name().into_inner()) == b"txbxContent" {
                    // Drop text box contents cleanly per OD-3.
                    skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_drawing_tag(
                    &e,
                    &mut is_floating,
                    &mut alt_text,
                    &mut has_textbox,
                    &mut has_shape_or_chart,
                    &mut found_blip_rel,
                    &mut found_svg_blip_rel,
                )?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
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

    if has_textbox {
        ctx.stats.text_boxes_dropped = ctx.stats.text_boxes_dropped.saturating_add(1);
        return Ok(());
    }
    // Prefer vector `<asvg:svgBlip>` over raster `<a:blip>` fallback when both are present,
    // automatically falling back to `<a:blip>` if the SVG is linked, missing, or invalid (`W4E-09`).
    let mut imported_image = false;
    let has_raster_fallback = found_blip_rel.is_some();
    if let Some((svg_rel_id, svg_is_link)) = found_svg_blip_rel {
        if svg_is_link {
            if !has_raster_fallback {
                let url = ctx
                    .rels
                    .by_id
                    .get(&svg_rel_id)
                    .map(|r| match &r.target {
                        RelTarget::External(u) => u.clone(),
                        RelTarget::Internal(p) => p.clone(),
                    })
                    .unwrap_or_else(|| svg_rel_id.clone());
                let path_s = short_path(ctx.part_path).into_owned();
                let url_s = short_path(&url).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_remote_image_omitted(path_s, url_s)
                });
            }
        } else if let Some(img) = ctx.resolve_image_rel_with_warnings(
            &svg_rel_id,
            alt_text.clone(),
            is_floating,
            !has_raster_fallback,
        )? {
            out_images.push(img);
            imported_image = true;
        }
    }
    if !imported_image {
        if let Some((rel_id, is_link)) = found_blip_rel {
            if is_link {
                let url = ctx
                    .rels
                    .by_id
                    .get(&rel_id)
                    .map(|r| match &r.target {
                        RelTarget::External(u) => u.clone(),
                        RelTarget::Internal(p) => p.clone(),
                    })
                    .unwrap_or_else(|| rel_id.clone());
                let path_s = short_path(ctx.part_path).into_owned();
                let url_s = short_path(&url).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_remote_image_omitted(path_s, url_s)
                });
            } else if let Some(img) = ctx.resolve_image_rel(&rel_id, alt_text, is_floating)? {
                out_images.push(img);
            }
        } else if has_shape_or_chart {
            ctx.stats.shapes_omitted = ctx.stats.shapes_omitted.saturating_add(1);
        }
    }
    Ok(())
}

fn inspect_drawing_tag(
    e: &BytesStart<'_>,
    is_floating: &mut bool,
    alt_text: &mut String,
    has_textbox: &mut bool,
    has_shape_or_chart: &mut bool,
    found_blip_rel: &mut Option<(String, bool)>,
    found_svg_blip_rel: &mut Option<(String, bool)>,
) -> Result<(), ImportError> {
    let loc = local_name(e.name().into_inner());
    match loc {
        b"anchor" => *is_floating = true,
        b"docPr" if alt_text.is_empty() => {
            if let Some(descr) = attr_value(e, b"descr")?.filter(|s| !s.trim().is_empty()) {
                *alt_text = descr.trim().to_string();
            } else if let Some(title) = attr_value(e, b"title")?.filter(|s| !s.trim().is_empty()) {
                *alt_text = title.trim().to_string();
            }
        }
        b"txbxContent" => *has_textbox = true,
        b"wsp" | b"chart" | b"relIds" | b"graphicData" => {
            // `graphicData` only marks shape if URI names diagram/chart/wordprocessingShape.
            if loc == b"graphicData" {
                if let Some(uri) = attr_value(e, b"uri")?
                    && (uri.contains("diagram")
                        || uri.contains("chart")
                        || uri.contains("wordprocessingShape")
                        || uri.contains("wordprocessingGroup"))
                {
                    *has_shape_or_chart = true;
                }
            } else {
                *has_shape_or_chart = true;
            }
        }
        b"blip" if found_blip_rel.is_none() => {
            if let Some(embed) = attr_value(e, b"embed")?.filter(|s| !s.is_empty()) {
                *found_blip_rel = Some((embed, false));
            } else if let Some(link) = attr_value(e, b"link")?.filter(|s| !s.is_empty()) {
                *found_blip_rel = Some((link, true));
            }
        }
        b"svgBlip" if found_svg_blip_rel.is_none() => {
            if let Some(embed) = attr_value(e, b"embed")?.filter(|s| !s.is_empty()) {
                *found_svg_blip_rel = Some((embed, false));
            } else if let Some(link) = attr_value(e, b"link")?.filter(|s| !s.is_empty()) {
                *found_svg_blip_rel = Some((link, true));
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_pict<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
    has_vml_hr: &mut bool,
) -> Result<(), ImportError> {
    let target_depth = *depth;
    let mut has_textbox = false;
    let mut img_rel: Option<(String, String)> = None; // (rId, alt)

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut img_rel)?;
                if matches!(
                    local_name(e.name().into_inner()),
                    b"textbox" | b"txbxContent"
                ) {
                    skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut img_rel)?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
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

    if has_textbox {
        ctx.stats.text_boxes_dropped = ctx.stats.text_boxes_dropped.saturating_add(1);
    } else if let Some((rel_id, alt)) = img_rel
        && let Some(img) = ctx.resolve_image_rel(&rel_id, alt, false)?
    {
        out_images.push(img);
    }
    Ok(())
}

fn inspect_pict_tag(
    e: &BytesStart<'_>,
    has_textbox: &mut bool,
    has_vml_hr: &mut bool,
    img_rel: &mut Option<(String, String)>,
) -> Result<(), ImportError> {
    match local_name(e.name().into_inner()) {
        b"rect" => {
            if let Some(hr) = attr_value(e, b"hr")?
                && matches!(hr.to_ascii_lowercase().as_str(), "t" | "true" | "1")
            {
                *has_vml_hr = true;
            }
        }
        b"textbox" | b"txbxContent" => *has_textbox = true,
        b"imagedata" if img_rel.is_none() => {
            let rid = attr_value_qualified(e, Some(b"r"), b"id")?
                .or(attr_value(e, b"relid")?)
                .or(attr_value(e, b"id")?);
            if let Some(id) = rid.filter(|s| !s.is_empty()) {
                let alt = attr_value(e, b"title")?.unwrap_or_default();
                *img_rel = Some((id, alt));
            }
        }
        _ => {}
    }
    Ok(())
}

fn extract_omath_text(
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                    )));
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

/// Parses a top-level `w:tbl` into `Block::Table { headers, rows }`, enforcing `MAX_TABLE_COLUMNS = 64`,
/// collecting embedded cell images into `out_images` (`W4D-04`), and billing rendered row footprints
/// against `ImportContentBudget` without padding ragged rows in memory (`W4D-23`).
fn parse_table<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<Option<Block>, ImportError> {
    let tbl_depth = *depth;
    let mut raw_rows: Vec<(bool, Vec<Vec<Inline>>)> = Vec::new();
    let mut is_complex = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                match local_name(e.name().into_inner()) {
                    b"tblPrChange" => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"tr" => {
                        // Bill every table row against the block budget early.
                        ctx.content_budget.add_blocks(1)?;
                        let (is_header, cells, row_complex) =
                            parse_table_row(reader, depth, ctx, out_images)?;
                        if row_complex {
                            is_complex = true;
                        }
                        if !cells.is_empty() {
                            raw_rows.push((is_header, cells));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(_)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < tbl_depth {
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

    if raw_rows.is_empty() {
        return Ok(None);
    }

    // Image-only tables (zero text in every cell, images extracted to `out_images`) do not emit
    // an empty ruled `Block::Table` (`L-7`).
    let has_any_cell_content = raw_rows
        .iter()
        .any(|(_, row)| row.iter().any(|cell| !cell.is_empty()));
    if !has_any_cell_content && !out_images.is_empty() {
        return Ok(None);
    }

    let max_cols = raw_rows
        .iter()
        .map(|(_, r)| r.len())
        .max()
        .unwrap_or(0)
        .min(MAX_TABLE_COLUMNS);
    if max_cols == 0 {
        return Ok(None);
    }

    for (_, row) in &mut raw_rows {
        if row.len() > MAX_TABLE_COLUMNS {
            row.truncate(MAX_TABLE_COLUMNS);
            is_complex = true;
        }
        // Bill rendered column footprint without allocating padded empty cells for short ragged rows (`W4D-23`).
        ctx.content_budget.add_inlines(max_cols.max(1))?;
    }

    let mut headers: Vec<Vec<Inline>> = Vec::new();
    let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
    let mut saw_header = false;
    for (is_hdr, cells) in raw_rows {
        if is_hdr && !saw_header && rows.is_empty() {
            headers = cells;
            saw_header = true;
        } else {
            if is_hdr && saw_header {
                is_complex = true;
            }
            rows.push(cells);
        }
    }

    if is_complex {
        ctx.stats.complex_tables_simplified = ctx.stats.complex_tables_simplified.saturating_add(1);
    }

    Ok(Some(Block::Table { headers, rows }))
}

fn parse_table_row<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<(bool, Vec<Vec<Inline>>, bool), ImportError> {
    let tr_depth = *depth;
    let mut in_tr_pr = false;
    let mut is_header = false;
    let mut cells: Vec<Vec<Inline>> = Vec::new();
    let mut row_complex = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if in_tr_pr {
                    if loc == b"trPrChange" {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    } else if loc == b"tblHeader"
                        && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref())
                    {
                        is_header = true;
                    }
                    continue;
                }
                match loc {
                    b"trPr" if *depth == tr_depth + 1 => in_tr_pr = true,
                    b"tc" => {
                        let (cell_inlines, cell_complex) =
                            parse_table_cell(reader, depth, ctx, out_images)?;
                        if cell_complex {
                            row_complex = true;
                        }
                        if cells.len() < MAX_TABLE_COLUMNS {
                            cells.push(cell_inlines);
                        } else {
                            row_complex = true;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                if in_tr_pr
                    && local_name(e.name().into_inner()) == b"tblHeader"
                    && parse_ooxml_bool(attr_value(&e, b"val")?.as_deref())
                {
                    is_header = true;
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                if in_tr_pr && local_name(e.name().into_inner()) == b"trPr" && *depth == tr_depth {
                    in_tr_pr = false;
                }
                if *depth < tr_depth {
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
    Ok((is_header, cells, row_complex))
}

fn parse_table_cell<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<(Vec<Inline>, bool), ImportError> {
    let tc_depth = *depth;
    let mut in_tc_pr = false;
    let mut cell_complex = false;
    let mut cell_paragraphs: Vec<Vec<Inline>> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                if in_tc_pr {
                    if loc == b"tcPrChange" {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    } else {
                        inspect_tc_pr_tag(&e, &mut cell_complex)?;
                    }
                    continue;
                }
                match loc {
                    b"tcPr" if *depth == tc_depth + 1 => in_tc_pr = true,
                    b"p" => {
                        let raw = parse_raw_paragraph(reader, depth, ctx)?;
                        out_images.extend(raw.images);
                        let cleaned = trim_inlines(merge_inlines(raw.inlines));
                        if !cleaned.is_empty() {
                            cell_paragraphs.push(cleaned);
                        }
                    }
                    b"tbl" => {
                        cell_complex = true;
                        let nested = extract_nested_table_content(reader, depth, ctx, out_images)?;
                        if !nested.is_empty() {
                            cell_paragraphs.push(nested);
                        }
                    }
                    b"del" | b"moveFrom" => {
                        ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                if in_tc_pr {
                    inspect_tc_pr_tag(&e, &mut cell_complex)?;
                }
            }
            Ok(Event::End(e)) => {
                *depth = depth.saturating_sub(1);
                if in_tc_pr && local_name(e.name().into_inner()) == b"tcPr" && *depth == tc_depth {
                    in_tc_pr = false;
                }
                if *depth < tc_depth {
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

    let mut joined = Vec::new();
    for (idx, p) in cell_paragraphs.into_iter().enumerate() {
        if idx > 0 {
            joined.push(Inline::LineBreak);
        }
        joined.extend(p);
    }
    let cleaned = trim_inlines(merge_inlines(joined));
    if !cleaned.is_empty() {
        // Footnote references are already billed pre-clone in `parse_run` (`W4D-01`).
        ctx.content_budget
            .add_inlines(count_non_footnote_inline_nodes(&cleaned))?;
        let non_note_plain = inlines_plain_text_without_footnotes(&cleaned);
        if !non_note_plain.is_empty() {
            ctx.content_budget.add_text_words(&non_note_plain)?;
        }
    }
    Ok((cleaned, cell_complex))
}

fn inspect_tc_pr_tag(e: &BytesStart<'_>, cell_complex: &mut bool) -> Result<(), ImportError> {
    match local_name(e.name().into_inner()) {
        b"gridSpan" => {
            if let Some(v) = attr_value(e, b"val")?
                && v.trim().parse::<usize>().unwrap_or(1) > 1
            {
                *cell_complex = true;
            }
        }
        b"vMerge" => {
            *cell_complex = true;
        }
        _ => {}
    }
    Ok(())
}

fn extract_nested_table_content<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<Vec<Inline>, ImportError> {
    let target_depth = *depth;
    let mut out: Vec<Inline> = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
                match local_name(e.name().into_inner()) {
                    b"p" => {
                        let raw = parse_raw_paragraph(reader, depth, ctx)?;
                        out_images.extend(raw.images);
                        let cleaned = trim_inlines(merge_inlines(raw.inlines));
                        if !cleaned.is_empty() {
                            if !out.is_empty() {
                                out.push(Inline::Text(" ".to_string()));
                            }
                            out.extend(cleaned);
                        }
                    }
                    b"del" | b"moveFrom" => {
                        ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"tblPrChange" | b"trPrChange" | b"tcPrChange" => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(_)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::InvalidStructure(format!(
                        "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                        ctx.part_path
                    )));
                }
                ctx.content_budget.add_xml_element()?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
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
    Ok(trim_inlines(merge_inlines(out)))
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
                    return Err(ImportError::InvalidStructure(format!(
                        "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                    )));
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

pub(crate) fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inl in inlines {
        inl.plain_text(&mut s);
    }
    s
}

/// Extracts plain text while excluding inline footnote bodies (`W4D-01`, `W4D-16`).
pub(crate) fn inlines_plain_text_without_footnotes(inlines: &[Inline]) -> String {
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

fn count_non_footnote_inline_nodes(inlines: &[Inline]) -> usize {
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

fn inlines_have_footnotes(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Footnote(_) => true,
        Inline::Emphasis(children) | Inline::Strong(children) => inlines_have_footnotes(children),
        _ => false,
    })
}

/// Collects all `Inline::Footnote` nodes from an inline slice so footnotes attached to heading
/// paragraphs can be preserved cleanly without embedding ` [note]` inside chapter titles (`W4D-16`).
pub(crate) fn extract_footnotes(inlines: &[Inline]) -> Vec<Inline> {
    fn walk(inlines: &[Inline], out: &mut Vec<Inline>) {
        for inl in inlines {
            match inl {
                Inline::Footnote(children) => out.push(Inline::Footnote(children.clone())),
                Inline::Emphasis(children) | Inline::Strong(children) => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(inlines, &mut out);
    out
}
