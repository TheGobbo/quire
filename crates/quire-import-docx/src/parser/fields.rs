use quick_xml::events::BytesStart;
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::attr_value;

pub(super) const MAX_FIELD_INSTR_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldKind {
    Drop,
    Hyperlink,
    Flatten,
}

#[derive(Debug)]
pub(super) struct ActiveField {
    in_result: bool,
    pub(super) instr: String,
    kind: Option<FieldKind>,
    counted: bool,
}

pub(super) fn classify_field_instr(instr: &str) -> FieldKind {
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

pub(super) fn field_suppresses_output(stack: &[ActiveField]) -> bool {
    stack
        .iter()
        .any(|f| !f.in_result || f.kind == Some(FieldKind::Drop))
}

pub(super) fn field_in_instruction(stack: &[ActiveField]) -> bool {
    stack.last().is_some_and(|f| !f.in_result)
}

pub(super) fn count_field(kind: FieldKind, stats: &mut DocxStats) {
    match kind {
        FieldKind::Drop => stats.fields_omitted = stats.fields_omitted.saturating_add(1),
        FieldKind::Hyperlink => stats.links_stripped = stats.links_stripped.saturating_add(1),
        FieldKind::Flatten => stats.fields_flattened = stats.fields_flattened.saturating_add(1),
    }
}

pub(super) fn flush_unterminated_fields(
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
        warnings.push_structured_summary(StructuredWarning::general(format!(
            "{}: unterminated Word field reached end of document; trailing suppressed content was omitted",
            short_path(part_path)
        )));
    }
}

/// Follows the fields of a paragraph that a book layout generated, which the book gets nothing
/// from. `open` counts those that start in it. One that has no end there is forgotten, so it can
/// never hide the text after it, and only the end of a field from before reaches `stack`.
pub(super) fn follow_generated_fld_char(
    e: &BytesStart<'_>,
    open: &mut usize,
    stack: &mut Vec<ActiveField>,
    stats: &mut DocxStats,
) -> Result<(), ImportError> {
    match attr_value(e, b"fldCharType")?.as_deref() {
        Some("begin") => *open += 1,
        Some("end") if *open > 0 => *open -= 1,
        Some(_) if *open == 0 => handle_fld_char(e, stack, stats)?,
        _ => {}
    }
    Ok(())
}

pub(super) fn handle_fld_char(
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
