use std::collections::HashMap;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, count_inline_bytes, count_inline_nodes,
    count_inline_words, format_bounded_display, short_path,
};
use quire_core::importer::postprocess::normalize_inlines as trim_inlines;
use quire_core::importer::zip_io::{ZipBudget, ZipIndex, read_zip_string};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::Inline;
use quire_core::policy::{MAX_FOOTNOTE_DEFS, MAX_NESTING_DEPTH};

use crate::opc::{RelMap, attr_id, attr_value_capped, local_name, skip_subtree};
use crate::parser::{DocxStats, OpenFields, RunParserEnv, parse_paragraph_inlines_in_note};
use crate::styles::StyleSheet;

/// Longest footnote or endnote ID kept, in UTF-8 bytes (`L5`/`L8`).
pub(crate) const MAX_NOTE_ID_BYTES: usize = 64;

/// Pre-parsed footnote or endnote definition with precomputed budget metrics so repeated
/// `w:footnoteReference` / `w:endnoteReference` occurrences can charge `ImportContentBudget`
/// before cloning.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedNote {
    /// Nothing for a note that holds only paragraphs of a book layout. It is kept, so a reference
    /// to it is no broken one.
    pub(crate) inlines: Vec<Inline>,
    pub(crate) inline_count: usize,
    pub(crate) word_count: usize,
    pub(crate) text_bytes: usize,
}

/// Pre-parsed footnote or endnote definitions keyed by OOXML `w:id`.
pub(crate) type NoteMap = HashMap<String, ParsedNote>;

/// Loads and parses `word/footnotes.xml` or `word/endnotes.xml`, skipping built-in OOXML
/// separator entries (`id = -1`, `id = 0`, `w:type="separator"` / `"continuationSeparator"`),
/// and stripping leading `w:footnoteRef` / `w:endnoteRef` markers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn load_notes_part<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    part_path: &str,
    note_tag: &[u8],
    rels: &RelMap,
    styles: &StyleSheet,
    zip_budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
    stats: &mut DocxStats,
) -> Result<NoteMap, ImportError> {
    if zip_index.resolve(part_path).is_none() {
        return Ok(NoteMap::new());
    }
    let xml = read_zip_string(archive, zip_index, part_path, zip_budget, warnings)?;
    parse_notes_xml(
        &xml,
        part_path,
        note_tag,
        rels,
        styles,
        content_budget,
        warnings,
        stats,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_notes_xml(
    xml: &str,
    part_path: &str,
    note_tag: &[u8],
    rels: &RelMap,
    styles: &StyleSheet,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
    stats: &mut DocxStats,
) -> Result<NoteMap, ImportError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut notes = NoteMap::new();
    let mut depth = 0usize;
    let mut omitted_over_cap = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                if local_name(e.name().as_ref()) == note_tag {
                    let note_id = attr_id(&e, b"id", MAX_NOTE_ID_BYTES)?.unwrap_or_default();
                    let note_type = attr_value_capped(&e, b"type", 32)?.unwrap_or_default();
                    let is_separator = matches!(note_id.as_str(), "" | "-1" | "0")
                        || matches!(
                            note_type.as_str(),
                            "separator" | "continuationSeparator" | "continuationNotice"
                        );
                    if !is_separator
                        && notes.len() >= MAX_FOOTNOTE_DEFS
                        && !notes.contains_key(&note_id)
                    {
                        omitted_over_cap = omitted_over_cap.saturating_add(1);
                        skip_subtree(&mut reader, &mut depth, part_path, content_budget)?;
                        continue;
                    }
                    let note_depth = depth;
                    let mut paragraphs: Vec<Vec<Inline>> = Vec::new();
                    let mut has_generated = false;
                    let mut fields = OpenFields::default();
                    // The table cells that are open, by their depth, with the fields around each.
                    let mut cells: Vec<(usize, OpenFields)> = Vec::new();
                    let env = RunParserEnv { styles, rels };

                    // Read inner paragraphs until matching closing `note_tag`.
                    loop {
                        match reader.read_event() {
                            Ok(Event::Start(inner)) => {
                                depth += 1;
                                if depth > MAX_NESTING_DEPTH {
                                    return Err(ImportError::invalid_structure(
                                        ImportStructureReason::DocxStructure,
                                        format!(
                                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                                        ),
                                    ));
                                }
                                content_budget.add_xml_element()?;
                                let tag = local_name(inner.name().into_inner());
                                if tag == b"tc" {
                                    cells.push((depth, fields.enter_cell(stats)));
                                } else if tag == b"p" && !is_separator {
                                    match parse_paragraph_inlines_in_note(
                                        &mut reader,
                                        &mut depth,
                                        part_path,
                                        &env,
                                        content_budget,
                                        &mut fields,
                                        stats,
                                    )? {
                                        None => has_generated = true,
                                        Some(inlines) if inlines.is_empty() => {}
                                        Some(inlines) => paragraphs.push(inlines),
                                    }
                                }
                            }
                            Ok(Event::Empty(_)) => {
                                if depth + 1 > MAX_NESTING_DEPTH {
                                    return Err(ImportError::invalid_structure(
                                        ImportStructureReason::DocxStructure,
                                        format!(
                                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                                        ),
                                    ));
                                }
                                content_budget.add_xml_element()?;
                            }
                            Ok(Event::End(_)) => {
                                depth = depth.saturating_sub(1);
                                if let Some((_, around)) = cells.pop_if(|(cell, _)| depth < *cell) {
                                    fields.leave_cell(around, stats, part_path, warnings);
                                }
                                if depth < note_depth {
                                    break;
                                }
                            }
                            Ok(Event::Eof) => break,
                            Err(err) => {
                                return Err(ImportError::Parse(format_bounded_display(
                                    part_path, &err,
                                )));
                            }
                            _ => {}
                        }
                    }
                    // A file that is cut short leaves its cells open.
                    while let Some((_, around)) = cells.pop() {
                        fields.leave_cell(around, stats, part_path, warnings);
                    }
                    fields.finish(stats, part_path, warnings);

                    let mut joined = Vec::new();
                    for (idx, p) in paragraphs.into_iter().enumerate() {
                        if idx > 0 {
                            joined.push(Inline::LineBreak);
                        }
                        joined.extend(p);
                    }
                    let cleaned = trim_inlines(merge_inlines(joined));
                    if !cleaned.is_empty() {
                        let inline_count = count_inline_nodes(&cleaned);
                        let word_count = count_inline_words(&cleaned);
                        let text_bytes = count_inline_bytes(&cleaned);
                        content_budget.add_inlines(inline_count)?;
                        notes.insert(
                            note_id,
                            ParsedNote {
                                inlines: cleaned,
                                inline_count,
                                word_count,
                                text_bytes,
                            },
                        );
                    } else if has_generated {
                        notes.insert(note_id, ParsedNote::default());
                    }
                }
            }
            Ok(Event::Empty(_)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(part_path, &err)));
            }
            _ => {}
        }
    }
    if omitted_over_cap > 0 {
        let kind_label = if note_tag == b"endnote" {
            "endnote"
        } else {
            "footnote"
        };
        warnings.push_structured_summary(StructuredWarning::general(format!(
            "{}: {omitted_over_cap} {kind_label} definition(s) exceeded the {MAX_FOOTNOTE_DEFS}-note limit and were omitted",
            short_path(part_path)
        )));
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_summary_warning_when_note_definitions_exceed_cap() {
        let mut xml = String::with_capacity((MAX_FOOTNOTE_DEFS + 3) * 64 + 128);
        xml.push_str(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        );
        for id in 1..=(MAX_FOOTNOTE_DEFS + 2) {
            xml.push_str(&format!(
                r#"<w:footnote w:id="{id}"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#
            ));
        }
        xml.push_str("</w:footnotes>");

        let rels = RelMap::default();
        let styles = StyleSheet::default();
        let mut budget = ImportContentBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut stats = DocxStats::default();
        let map = parse_notes_xml(
            &xml,
            "word/footnotes.xml",
            b"footnote",
            &rels,
            &styles,
            &mut budget,
            &mut warnings,
            &mut stats,
        )
        .expect("parse footnotes past cap");

        assert_eq!(map.len(), MAX_FOOTNOTE_DEFS);
        let msgs = warnings.into_structured_vec();
        assert!(
            msgs.iter()
                .any(|m| m.message.contains("2 footnote definition(s) exceeded")),
            "expected note-cap overflow warning, got: {msgs:?}"
        );
    }
}
