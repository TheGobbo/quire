use std::ops::{Range, RangeInclusive};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::{attr_value, event_text, local_name, truncate_str_bytes};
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

#[derive(Debug, Clone)]
struct ActiveField {
    in_result: bool,
    instr: String,
    kind: Option<FieldKind>,
    /// The field is in the warnings, or it stands in what Quire generated and has no place there.
    counted: bool,
    /// The field begins where that of a generated contents list does. Whether it is one is in its
    /// instruction, which can come in a later paragraph.
    may_be_generated_list: bool,
}

impl ActiveField {
    /// Whether the field holds a contents list that Quire generated.
    fn is_generated_list(&self) -> bool {
        self.may_be_generated_list && field_keyword(&self.instr).eq_ignore_ascii_case("TOC")
    }

    /// Whether the field may be that of a generated list and has nothing yet that tells. It hides
    /// nothing until then, so one that never gets an instruction costs the book no text.
    fn is_undecided(&self) -> bool {
        self.may_be_generated_list && !self.in_result && self.instr.is_empty()
    }

    fn hides(&self) -> bool {
        !self.is_undecided() && (!self.in_result || self.kind == Some(FieldKind::Drop))
    }

    fn needs_count(&self) -> bool {
        !self.counted && !self.is_undecided() && !self.is_generated_list()
    }
}

fn field_keyword(instr: &str) -> &str {
    instr
        .split(|c: char| c.is_ascii_whitespace() || c == '"' || c == '\\')
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

pub(super) fn classify_field_instr(instr: &str) -> FieldKind {
    match field_keyword(instr).to_ascii_uppercase().as_str() {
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

/// Adds to an instruction what still fits, without the spaces that it starts with.
fn push_instr(instr: &mut String, text: &str) {
    let text = if instr.is_empty() {
        text.trim_ascii_start()
    } else {
        text
    };
    let room = MAX_FIELD_INSTR_BYTES.saturating_sub(instr.len());
    instr.push_str(truncate_str_bytes(text, room));
}

fn has_generated_list(fields: &[ActiveField]) -> bool {
    fields.iter().any(ActiveField::is_generated_list)
}

/// Where the outermost generated contents list of `fields` is. Without one, where the undecided
/// fields at their end start, or the end.
fn list_start(fields: &[ActiveField]) -> usize {
    fields
        .iter()
        .position(ActiveField::is_generated_list)
        .or_else(|| {
            let decided = fields.iter().rposition(|field| !field.is_undecided())?;
            Some(decided + 1)
        })
        .unwrap_or(0)
}

/// Whether an element of a paragraph holds something of the book, or something that a tracked
/// change took out of it.
fn holds_content(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"t" | b"tab"
            | b"br"
            | b"cr"
            | b"sym"
            | b"noBreakHyphen"
            | b"ruby"
            | b"drawing"
            | b"pict"
            | b"footnoteReference"
            | b"endnoteReference"
            | b"oMath"
            | b"oMathPara"
            | b"fldSimple"
            | b"del"
            | b"moveFrom"
    )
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
#[derive(Clone, Default)]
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
    /// Where in the part a generated contents list opens in the paragraph, up to the instruction of
    /// its field. A tracked change around the start of the list comes before the field.
    list_opening: Option<RangeInclusive<u64>>,
    /// The title of a generated contents list came last, with nothing of the book after it, so the
    /// field of the list comes next.
    follows_contents_title: bool,
}

impl OpenFields {
    /// Whether the book gets nothing of what comes next.
    pub(super) fn hides(&self) -> bool {
        let (before, own) = self.open.split_at(self.from_before);
        let around = match self.paragraph {
            // No line of a contents list has words in a style of the manuscript, so a list that is
            // still open here has lost its end.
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
            ParagraphKind::ContentsEntry => has_generated_list(&self.open),
        }
    }

    /// Counts for the warnings what `runs` has just read, unless Quire generated it.
    pub(super) fn report(
        &self,
        runs: &Reader<&[u8]>,
        stats: &mut DocxStats,
        count: impl FnOnce(&mut DocxStats),
    ) {
        let opens_list = (self.list_opening.as_ref())
            .is_some_and(|opening| opening.contains(&runs.buffer_position()));
        if !opens_list && !self.in_generated() {
            count(stats);
        }
    }

    /// Reads a `w:fldSimple` with this instruction, and returns whether the book leaves it out.
    pub(super) fn omits_simple_field(&self, instr: &str, stats: &mut DocxStats) -> bool {
        let kind = classify_field_instr(instr);
        if !self.in_generated() {
            count_field(kind, stats);
        }
        kind == FieldKind::Drop
    }

    /// Notes the style of the paragraph, whose runs come next in `runs`.
    pub(super) fn start_runs(&mut self, paragraph: ParagraphKind, runs: &Reader<&[u8]>) {
        self.paragraph = paragraph;
        if paragraph != ParagraphKind::ContentsEntry {
            return;
        }
        self.holds_generated_list = has_generated_list(&self.open);
        if !self.holds_generated_list && (self.follows_contents_title || self.may_get_list()) {
            self.list_opening = self.find_list_opening(runs.clone());
        }
    }

    /// Whether a generated contents list is open, or a field that may turn out to be one.
    fn may_get_list(&self) -> bool {
        list_start(&self.open) < self.open.len()
    }

    /// Reads ahead in the paragraph, with the fields as they are here, to the instruction that makes
    /// one of them a generated contents list. The list opens after the last thing of the writer's
    /// that comes before.
    fn find_list_opening(&self, mut runs: Reader<&[u8]>) -> Option<RangeInclusive<u64>> {
        let mut fields = self.clone();
        let mut uncounted = DocxStats::default();
        let mut from = runs.buffer_position();
        let mut depth = 0usize;
        let mut in_instr = false;
        loop {
            let event = runs.read_event().ok()?;
            match &event {
                Event::Start(e) | Event::Empty(e) => {
                    let tag = local_name(e.name().into_inner());
                    let has_end = matches!(event, Event::Start(_));
                    if holds_content(tag) {
                        if has_end {
                            runs.read_to_end(e.name()).ok()?;
                        }
                        from = runs.buffer_position();
                        continue;
                    }
                    if tag == b"fldChar" {
                        fields.follow(e, &mut uncounted).ok()?;
                    }
                    in_instr = has_end && tag == b"instrText";
                    depth += usize::from(has_end);
                }
                Event::End(_) => {
                    in_instr = false;
                    // The paragraph ends below its first level.
                    depth = depth.checked_sub(1)?;
                }
                Event::Eof => return None,
                _ if in_instr => {
                    if let Some(text) = event_text(&event) {
                        fields.read_instr(&text);
                    }
                    if has_generated_list(&fields.open) {
                        return Some(from..=runs.buffer_position());
                    }
                }
                _ => {}
            }
        }
    }

    /// Follows a `w:fldChar`.
    pub(super) fn follow(
        &mut self,
        e: &BytesStart<'_>,
        stats: &mut DocxStats,
    ) -> Result<(), ImportError> {
        let step = attr_value(e, b"fldCharType")?;
        if step.as_deref() == Some("begin") && self.paragraph == ParagraphKind::Manuscript {
            // A list that is still open has lost its end, and must not take the room of this field.
            self.forget_generated_list();
        }
        let is_past_limit = self.past_limit > 0;
        match step.as_deref() {
            Some("begin") if is_past_limit || self.open.len() == MAX_OPEN_FIELDS => {
                self.past_limit += 1;
            }
            Some("begin") => self.open.push(ActiveField {
                in_result: false,
                instr: String::new(),
                kind: None,
                counted: self.in_generated(),
                may_be_generated_list: match self.paragraph {
                    ParagraphKind::Manuscript => false,
                    ParagraphKind::Generated { .. } => true,
                    ParagraphKind::ContentsEntry => self.follows_contents_title,
                },
            }),
            Some("separate") if !is_past_limit => {
                if let Some(top) = self.open.last_mut() {
                    let kind = classify_field_instr(&top.instr);
                    top.kind = Some(kind);
                    top.in_result = true;
                    if top.needs_count() {
                        top.counted = true;
                        count_field(kind, stats);
                    }
                }
            }
            Some("end") if is_past_limit => self.past_limit -= 1,
            Some("end") => {
                if let Some(top) = self.open.pop()
                    && top.needs_count()
                    && !top.instr.is_empty()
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
        let Some(top) = self.open.last_mut().filter(|field| !field.in_result) else {
            return;
        };
        push_instr(&mut top.instr, text);
        if top.is_generated_list() {
            self.holds_generated_list = true;
            self.follows_contents_title = false;
        }
    }

    /// Ends the paragraph and returns whether Quire generated it. `has_content` tells whether the
    /// paragraph gives the book more than spaces, and `ends_section` whether a section ends in it.
    ///
    /// A generated contents list that lost the end of its field ends with its section, or with the
    /// first words or the first field of the manuscript, so it can never take in the text after it.
    /// An empty paragraph between its lines does not end it.
    pub(super) fn end_paragraph(
        &mut self,
        has_content: bool,
        style: &ResolvedParagraphStyle,
        ends_section: bool,
    ) -> bool {
        let paragraph = std::mem::take(&mut self.paragraph);
        let holds_list = std::mem::take(&mut self.holds_generated_list);
        self.list_opening = None;
        let is_generated = match paragraph {
            ParagraphKind::Manuscript => false,
            ParagraphKind::ContentsEntry => (holds_list || self.may_get_list()) && !has_content,
            ParagraphKind::Generated { .. } => {
                // Any other field that starts here and has no end here has lost it.
                let (before, own) = self.open.split_at(self.from_before);
                if !has_generated_list(before) {
                    self.forget(self.from_before..self.from_before + list_start(own));
                }
                true
            }
        };
        let is_of_the_book = !is_generated
            && (has_content || style.names_manuscript_part() || self.open.len() > self.from_before);
        if ends_section || is_of_the_book && paragraph == ParagraphKind::Manuscript {
            self.forget_generated_list();
        }
        self.follows_contents_title = !ends_section
            && match paragraph {
                ParagraphKind::Generated {
                    is_contents_title: true,
                } => true,
                _ => self.follows_contents_title && !is_of_the_book,
            };
        self.from_before = self.open.len();
        is_generated
    }

    /// Starts a table cell, which has fields of its own, and returns the fields around it. A
    /// generated contents list that comes before the table ends there.
    pub(crate) fn enter_cell(&mut self) -> Self {
        self.forget_generated_list();
        self.follows_contents_title = false;
        let cell = Self {
            is_hidden: self.hides(),
            ..Self::default()
        };
        std::mem::replace(self, cell)
    }

    /// Ends a table cell and goes back to the fields `around` it.
    pub(crate) fn leave_cell(
        &mut self,
        around: Self,
        stats: &mut DocxStats,
        part_path: &str,
        warnings: &mut ImportWarningLog,
    ) {
        std::mem::replace(self, around).finish(stats, part_path, warnings);
    }

    /// Ends the text. A field that is still open has lost its end.
    pub(crate) fn finish(
        mut self,
        stats: &mut DocxStats,
        part_path: &str,
        warnings: &mut ImportWarningLog,
    ) {
        self.forget_generated_list();
        let hid_text = self.open.iter().any(ActiveField::hides);
        let mut counts_omitted = false;
        for field in self.open.iter().filter(|field| field.needs_count()) {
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

    /// Ends the generated contents list, with the fields that are in it, and the fields that have no
    /// instruction yet to make them one.
    fn forget_generated_list(&mut self) {
        self.forget(list_start(&self.open)..self.open.len());
    }

    fn forget(&mut self, fields: Range<usize>) {
        if !fields.is_empty() && fields.end == self.open.len() {
            self.past_limit = 0;
        }
        self.open.drain(fields);
        self.from_before = self.from_before.min(self.open.len());
    }
}
