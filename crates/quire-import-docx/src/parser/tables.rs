use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::edit::normalize_inlines as merge_inlines;
use quire_core::importer::budget::format_bounded_display;
use quire_core::importer::postprocess::normalize_inlines as trim_inlines;
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{Block, Inline};
use quire_core::policy::{MAX_NESTING_DEPTH, MAX_TABLE_COLUMNS};

use super::DocxParseContext;
use super::paragraph::{ParsedParaRaw, list_level, parse_raw_paragraph};
use super::runs::{count_non_footnote_inline_nodes, inlines_plain_text_without_footnotes};
use crate::opc::{attr_value, local_name, skip_subtree};
use crate::styles::parse_ooxml_bool;

/// Whose paragraphs a table, or a part of one, holds.
#[derive(Clone, Copy, Default)]
struct Provenance {
    /// Some that a book layout generated.
    generated: bool,
    /// Some of the manuscript, empty ones too.
    manuscript: bool,
}

impl Provenance {
    fn of(raw: &ParsedParaRaw) -> Self {
        Self {
            generated: raw.is_generated,
            manuscript: !raw.is_generated,
        }
    }

    /// A paragraph written as one empty tag names no style, so Quire did not generate it.
    fn note_empty_element(&mut self, e: &BytesStart<'_>) {
        self.manuscript |= local_name(e.name().into_inner()) == b"p";
    }

    fn add(&mut self, part: Self) {
        self.generated |= part.generated;
        self.manuscript |= part.manuscript;
    }

    /// Whether the table is no part of the manuscript. One without words can be the writer's.
    fn is_generated(self) -> bool {
        self.generated && !self.manuscript
    }
}

impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
    /// Reads a table cell with `read`, in fields of its own.
    fn in_cell<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, ImportError>,
    ) -> Result<T, ImportError> {
        let cell = self.fields.enter_cell();
        let around = std::mem::replace(&mut self.fields, cell);
        let content = read(self)?;
        std::mem::replace(&mut self.fields, around).finish(
            self.stats,
            self.part_path,
            self.warnings,
        );
        Ok(content)
    }
}

/// Parses a top-level `w:tbl` into `Block::Table { headers, rows }`, enforcing `MAX_TABLE_COLUMNS = 64`,
/// collecting embedded cell images into `out_images`, and billing rendered row footprints
/// against `ImportContentBudget` without padding ragged rows in memory.
pub(super) fn parse_table<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<Option<Block>, ImportError> {
    let tbl_depth = *depth;
    let mut raw_rows: Vec<(bool, Vec<Vec<Inline>>)> = Vec::new();
    let mut is_complex = false;
    let mut provenance = Provenance::default();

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
                match local_name(e.name().into_inner()) {
                    b"tblPrChange" => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                    }
                    b"tr" => {
                        // Bill every table row against the block budget early.
                        ctx.content_budget.add_blocks(1)?;
                        let (is_header, cells, row_complex) =
                            parse_table_row(reader, depth, ctx, out_images, &mut provenance)?;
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
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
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

    if raw_rows.is_empty() || provenance.is_generated() {
        return Ok(None);
    }

    // Image-only tables (zero text in every cell, images extracted to `out_images`) do not emit
    // an empty ruled `Block::Table`.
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
        // Bill rendered column footprint without allocating padded empty cells for short ragged rows.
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
    provenance: &mut Provenance,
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
                        let (cell_inlines, cell_complex) = ctx.in_cell(|ctx| {
                            parse_table_cell(reader, depth, ctx, out_images, provenance)
                        })?;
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
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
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
    provenance: &mut Provenance,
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
                        let cleaned =
                            parse_table_paragraph(reader, depth, ctx, out_images, provenance)?;
                        if !cleaned.is_empty() {
                            cell_paragraphs.push(cleaned);
                        }
                    }
                    b"tbl" => {
                        let mut own = Provenance::default();
                        let nested =
                            extract_nested_table_content(reader, depth, ctx, out_images, &mut own)?;
                        provenance.add(own);
                        cell_complex |= !own.is_generated();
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
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                if in_tc_pr {
                    inspect_tc_pr_tag(&e, &mut cell_complex)?;
                } else {
                    provenance.note_empty_element(&e);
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
        // Footnote references are already billed pre-clone in `parse_run`.
        ctx.content_budget
            .add_inlines(count_non_footnote_inline_nodes(&cleaned))?;
        let non_note_plain = inlines_plain_text_without_footnotes(&cleaned);
        if !non_note_plain.is_empty() {
            ctx.content_budget.add_text_words(&non_note_plain)?;
        }
    }
    Ok((cleaned, cell_complex))
}

/// Reads the text of a paragraph in a cell, and its images into `out_images`. A paragraph in a list
/// has its number there, so that the ones after the table count on from it.
fn parse_table_paragraph<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
    provenance: &mut Provenance,
) -> Result<Vec<Inline>, ImportError> {
    let raw = parse_raw_paragraph(reader, depth, ctx)?;
    provenance.add(Provenance::of(&raw));
    let style = ctx.styles.resolve_paragraph(raw.style_id.as_deref());
    let list_level = list_level(ctx, &raw, &style);
    let cleaned = trim_inlines(merge_inlines(raw.inlines));
    if let Some((num_id, ilvl)) = list_level
        && !(cleaned.is_empty() && raw.images.is_empty())
    {
        ctx.numbering_tracker.advance(ctx.numbering, &num_id, ilvl);
    }
    out_images.extend(raw.images);
    Ok(cleaned)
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

/// Reads the text of a table in a cell, or of one of the cells of that table, as one line. Its images
/// go into `out_images`.
fn extract_nested_table_content<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
    provenance: &mut Provenance,
) -> Result<Vec<Inline>, ImportError> {
    let target_depth = *depth;
    let mut out: Vec<Inline> = Vec::new();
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
                let cleaned = match local_name(e.name().into_inner()) {
                    b"p" => parse_table_paragraph(reader, depth, ctx, out_images, provenance)?,
                    b"tc" => ctx.in_cell(|ctx| {
                        extract_nested_table_content(reader, depth, ctx, out_images, provenance)
                    })?,
                    b"del" | b"moveFrom" => {
                        ctx.stats.track_deletions = ctx.stats.track_deletions.saturating_add(1);
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        continue;
                    }
                    b"tblPrChange" | b"trPrChange" | b"tcPrChange" => {
                        skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                        continue;
                    }
                    _ => continue,
                };
                if !cleaned.is_empty() {
                    if !out.is_empty() {
                        out.push(Inline::Text(" ".to_string()));
                    }
                    out.extend(cleaned);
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
                provenance.note_empty_element(&e);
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
