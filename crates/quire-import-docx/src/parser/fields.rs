use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::{attr_value, local_name, truncate_str_bytes};

const MAX_FIELD_INSTR_BYTES: usize = 256;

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
    /// The field of a contents list that Quire generated. The styles of its lines keep them out of
    /// the book, so it hides nothing itself and no warning counts it.
    is_generated_contents: bool,
}

impl ActiveField {
    fn generated_contents() -> Self {
        Self {
            in_result: true,
            instr: String::new(),
            kind: None,
            counted: true,
            is_generated_contents: true,
        }
    }
}

fn field_keyword(instr: &str) -> String {
    instr
        .split(|c: char| c.is_ascii_whitespace() || c == '"' || c == '\\')
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_ascii_uppercase()
}

fn is_contents_instr(instr: &str) -> bool {
    field_keyword(instr) == "TOC"
}

pub(super) fn classify_field_instr(instr: &str) -> FieldKind {
    match field_keyword(instr).as_str() {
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

/// The fields of one paragraph that a book layout generated, which the book gets nothing from. One
/// that has no end there is forgotten, so it can never hide the text after it. Only the field of a
/// contents list runs on, over the lines of the list.
#[derive(Default)]
pub(super) struct GeneratedFields {
    /// Those that start in the paragraph and are still open.
    open: usize,
    /// The instruction of the outermost of them.
    instr: String,
    has_result: bool,
}

impl GeneratedFields {
    /// Follows a `w:fldChar`. Only the end of a field from before the paragraph reaches `stack`.
    pub(super) fn follow(
        &mut self,
        e: &BytesStart<'_>,
        stack: &mut Vec<ActiveField>,
        stats: &mut DocxStats,
    ) -> Result<(), ImportError> {
        match attr_value(e, b"fldCharType")?.as_deref() {
            Some("begin") => {
                if self.open == 0 {
                    self.instr.clear();
                    self.has_result = false;
                }
                self.open += 1;
            }
            Some("end") if self.open > 0 => self.open -= 1,
            Some(_) if self.open == 0 => handle_fld_char(e, stack, stats)?,
            Some("separate") if self.open == 1 => self.has_result = true,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn read_instr(&mut self, text: &str) {
        if self.open == 1 && !self.has_result {
            push_instr(&mut self.instr, text);
        }
    }

    /// Ends the paragraph. A contents list that starts in it stays open on `stack`.
    pub(super) fn finish(self, stack: &mut Vec<ActiveField>) {
        if self.open > 0 && is_contents_instr(&self.instr) && !in_generated_contents(stack) {
            stack.push(ActiveField::generated_contents());
        }
    }
}

/// Adds to an instruction what still fits.
pub(super) fn push_instr(instr: &mut String, text: &str) {
    let room = MAX_FIELD_INSTR_BYTES.saturating_sub(instr.len());
    instr.push_str(truncate_str_bytes(text, room));
}

/// Whether a contents list that Quire generated is open.
pub(super) fn in_generated_contents(stack: &[ActiveField]) -> bool {
    stack.iter().any(|field| field.is_generated_contents)
}

/// Gives up on a generated contents list that never ended.
pub(super) fn forget_generated_contents(stack: &mut Vec<ActiveField>) {
    stack.retain(|field| !field.is_generated_contents);
}

/// Whether the runs that `ahead` comes to start with the field of a contents list.
pub(super) fn starts_with_contents_field(mut ahead: Reader<&[u8]>) -> bool {
    let mut in_instr = false;
    let mut instr = String::new();
    loop {
        match ahead.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match local_name(e.name().into_inner()) {
                b"instrText" => in_instr = true,
                // The instruction is over, or the paragraph has words of its own.
                b"fldChar" if !instr.is_empty() => return is_contents_instr(&instr),
                b"t" => return false,
                _ => {}
            },
            Ok(Event::Text(text)) if in_instr => push_instr(&mut instr, text.as_ref()),
            Ok(Event::End(e)) => match local_name(e.name().into_inner()) {
                b"instrText" => in_instr = false,
                b"p" => return is_contents_instr(&instr),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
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
                    is_generated_contents: false,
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
