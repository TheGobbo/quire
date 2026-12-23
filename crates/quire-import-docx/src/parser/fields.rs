use std::ops::Range;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::{attr_value, local_name, truncate_str_bytes};
use crate::styles::{ParagraphKind, ResolvedParagraphStyle};

const MAX_FIELD_INSTR_BYTES: usize = 256;
/// How many fields that stand in one another are followed.
const MAX_OPEN_FIELDS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldKind {
    Drop,
    Hyperlink,
    Flatten,
}

#[derive(Debug)]
struct ActiveField {
    in_result: bool,
    instr: String,
    kind: Option<FieldKind>,
    /// The field is in the warnings, or Quire generated it and it has no place there.
    counted: bool,
    /// The field holds a contents list that Quire generated.
    is_generated_list: bool,
}

impl ActiveField {
    fn hides(&self) -> bool {
        !self.in_result || self.kind == Some(FieldKind::Drop)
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

fn count_field(kind: FieldKind, stats: &mut DocxStats) {
    match kind {
        FieldKind::Drop => stats.fields_omitted = stats.fields_omitted.saturating_add(1),
        FieldKind::Hyperlink => stats.links_stripped = stats.links_stripped.saturating_add(1),
        FieldKind::Flatten => stats.fields_flattened = stats.fields_flattened.saturating_add(1),
    }
}

/// Adds to an instruction what still fits.
fn push_instr(instr: &mut String, text: &str) {
    let room = MAX_FIELD_INSTR_BYTES.saturating_sub(instr.len());
    instr.push_str(truncate_str_bytes(text, room));
}

/// Where the outermost generated contents list of `fields` is, or the end of `fields` without one.
fn list_start(fields: &[ActiveField]) -> usize {
    (fields.iter().position(|field| field.is_generated_list)).unwrap_or(fields.len())
}

/// Whether the runs that `ahead` comes to start with the field of a contents list.
fn starts_with_contents_field(mut ahead: Reader<&[u8]>) -> bool {
    let mut has_field = false;
    let mut in_instr = false;
    let mut instr = String::new();
    loop {
        match ahead.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match local_name(e.name().into_inner()) {
                // The instruction is over, or the paragraph has words of its own.
                b"fldChar" if !instr.is_empty() => return is_contents_instr(&instr),
                b"fldChar" => has_field = true,
                b"instrText" => in_instr = has_field,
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

/// The complex fields that are open at one place of a text, and whose text the place is in.
///
/// The body, each table cell and each note have fields of their own, since no field runs from one
/// into another. A field runs on over the paragraphs of its text, with the fields in it.
///
/// Quire generates paragraphs, which hold nothing of the book, and one field that runs over several
/// of them: a contents list. Word sets the lines of the list in styles of its own, which the
/// contents of the writer have too, so such a line is Quire's only as far as the field reaches. No
/// warning counts what Quire generated.
#[derive(Default)]
pub(crate) struct OpenFields {
    open: Vec<ActiveField>,
    /// The open fields past `MAX_OPEN_FIELDS`. They are counted, so every end finds its own field.
    past_limit: usize,
    /// The text stands in a field around it that hides it.
    is_hidden: bool,
    paragraph: ParagraphKind,
    /// How many of the open fields come from before the paragraph.
    from_before: usize,
    /// A generated contents list starts in the paragraph or runs into it.
    holds_generated_list: bool,
    /// The title of a generated contents list came last, so its field comes next.
    follows_contents_title: bool,
}

impl OpenFields {
    /// Whether the book gets nothing of what comes next.
    pub(super) fn hides(&self) -> bool {
        let (before, own) = self.open.split_at(self.from_before);
        let around = match self.paragraph {
            // No line of a contents list is in a style of the manuscript, so a list that is still
            // open here has lost its end.
            ParagraphKind::Manuscript => &before[..list_start(before)],
            ParagraphKind::ContentsEntry => before,
            ParagraphKind::Generated { .. } => return true,
        };
        self.is_hidden || around.iter().chain(own).any(ActiveField::hides)
    }

    /// Whether Quire generated what comes next.
    fn in_generated(&self) -> bool {
        match self.paragraph {
            ParagraphKind::Manuscript => false,
            ParagraphKind::Generated { .. } => true,
            ParagraphKind::ContentsEntry => {
                list_start(&self.open) < self.open.len()
                    || self.holds_generated_list && self.follows_contents_title
            }
        }
    }

    /// Counts something for the warnings, unless Quire generated it.
    pub(super) fn report(&self, stats: &mut DocxStats, count: impl FnOnce(&mut DocxStats)) {
        if !self.in_generated() {
            count(stats);
        }
    }

    /// Reads a `w:fldSimple` with this instruction, and returns whether the book leaves it out.
    pub(super) fn omits_simple_field(&self, instr: &str, stats: &mut DocxStats) -> bool {
        let kind = classify_field_instr(instr);
        self.report(stats, |stats| count_field(kind, stats));
        kind == FieldKind::Drop
    }

    /// Notes the style of the paragraph, whose runs come next in `runs`.
    pub(super) fn start_runs(&mut self, paragraph: ParagraphKind, runs: &Reader<&[u8]>) {
        self.paragraph = paragraph;
        self.holds_generated_list = paragraph == ParagraphKind::ContentsEntry
            && (list_start(&self.open) < self.open.len()
                || self.follows_contents_title && starts_with_contents_field(runs.clone()));
    }

    /// Follows a `w:fldChar`.
    pub(super) fn follow(
        &mut self,
        e: &BytesStart<'_>,
        stats: &mut DocxStats,
    ) -> Result<(), ImportError> {
        let is_past_limit = self.past_limit > 0;
        match attr_value(e, b"fldCharType")?.as_deref() {
            Some("begin") if is_past_limit || self.open.len() == MAX_OPEN_FIELDS => {
                self.past_limit += 1;
            }
            Some("begin") => self.open.push(ActiveField {
                in_result: false,
                instr: String::new(),
                kind: None,
                counted: self.in_generated(),
                is_generated_list: false,
            }),
            Some("separate") if !is_past_limit => {
                if let Some(top) = self.open.last_mut() {
                    let kind = classify_field_instr(&top.instr);
                    top.kind = Some(kind);
                    top.in_result = true;
                    if !top.counted {
                        top.counted = true;
                        count_field(kind, stats);
                    }
                }
            }
            Some("end") if is_past_limit => self.past_limit -= 1,
            Some("end") => {
                if let Some(top) = self.open.pop()
                    && !top.counted
                    && !top.instr.trim().is_empty()
                {
                    count_field(classify_field_instr(&top.instr), stats);
                }
                self.from_before = self.from_before.min(self.open.len());
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads the text of a `w:instrText`.
    pub(super) fn read_instr(&mut self, text: &str) {
        if self.past_limit > 0 {
            return;
        }
        let can_be_generated = self.open.len() > self.from_before
            && match self.paragraph {
                ParagraphKind::Manuscript => false,
                ParagraphKind::Generated { .. } => true,
                ParagraphKind::ContentsEntry => self.follows_contents_title,
            };
        let Some(top) = self.open.last_mut().filter(|field| !field.in_result) else {
            return;
        };
        push_instr(&mut top.instr, text);
        if can_be_generated && is_contents_instr(&top.instr) {
            top.counted = true;
            top.is_generated_list = true;
            self.holds_generated_list = true;
            self.follows_contents_title = false;
        }
    }

    /// Ends the paragraph and returns whether Quire generated it. `has_content` tells whether the
    /// paragraph gives the book more than spaces, and `ends_section` whether a section ends in it.
    ///
    /// A generated contents list that lost the end of its field ends with its section, or before
    /// the first paragraph of the manuscript, so it can never take in the text after it.
    pub(super) fn end_paragraph(
        &mut self,
        has_content: bool,
        style: &ResolvedParagraphStyle,
        ends_section: bool,
    ) -> bool {
        let paragraph = std::mem::take(&mut self.paragraph);
        let holds_list = std::mem::take(&mut self.holds_generated_list);
        let is_manuscript = paragraph == ParagraphKind::Manuscript;
        let is_generated = match paragraph {
            ParagraphKind::Manuscript => false,
            ParagraphKind::ContentsEntry => holds_list && !has_content,
            ParagraphKind::Generated { .. } => {
                // Any other field that starts here and has no end here has lost it.
                if list_start(&self.open[..self.from_before]) == self.from_before {
                    let list = self.from_before + list_start(&self.open[self.from_before..]);
                    self.forget(self.from_before..list);
                }
                true
            }
        };
        let is_of_the_book = !is_generated
            && (has_content || style.names_manuscript_part() || self.open.len() > self.from_before);
        if ends_section || is_manuscript && is_of_the_book {
            // A field that starts in a paragraph of the manuscript is the writer's.
            self.forget_generated_list(if is_manuscript {
                self.from_before
            } else {
                self.open.len()
            });
        }
        self.follows_contents_title = !ends_section
            && match paragraph {
                ParagraphKind::Generated { is_contents_title } => is_contents_title,
                _ => self.follows_contents_title && !is_of_the_book,
            };
        self.from_before = self.open.len();
        is_generated
    }

    /// The fields of a table cell, at the start of one. A generated contents list that comes before
    /// the table ends there.
    pub(super) fn enter_cell(&mut self) -> Self {
        self.forget_generated_list(self.open.len());
        self.from_before = self.open.len();
        self.follows_contents_title = false;
        Self {
            is_hidden: self.hides(),
            ..Self::default()
        }
    }

    /// Ends the text. A field that is still open has lost its end.
    pub(crate) fn finish(
        mut self,
        stats: &mut DocxStats,
        part_path: &str,
        warnings: &mut ImportWarningLog,
    ) {
        self.forget_generated_list(self.open.len());
        let hid_text = self.open.iter().any(ActiveField::hides);
        let mut counts_omitted = false;
        for field in self.open.iter().filter(|field| !field.counted) {
            let kind = if field.in_result {
                (field.kind).unwrap_or_else(|| classify_field_instr(&field.instr))
            } else {
                FieldKind::Drop
            };
            counts_omitted |= kind == FieldKind::Drop;
            count_field(kind, stats);
        }
        if hid_text {
            if !counts_omitted && stats.fields_omitted == 0 {
                stats.fields_omitted = stats.fields_omitted.saturating_add(1);
            }
            warnings.push_structured_summary(StructuredWarning::general(format!(
                "{}: unterminated Word field; the text it hid was omitted",
                short_path(part_path)
            )));
        }
    }

    /// Ends the generated contents list among the first `end` open fields, with those of them that
    /// are in it.
    fn forget_generated_list(&mut self, end: usize) {
        self.forget(list_start(&self.open[..end])..end);
    }

    fn forget(&mut self, fields: Range<usize>) {
        if !fields.is_empty() && fields.end == self.open.len() {
            self.past_limit = 0;
        }
        self.open.drain(fields);
    }
}
