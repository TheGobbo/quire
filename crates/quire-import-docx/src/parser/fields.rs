use quick_xml::events::BytesStart;
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::{attr_value, truncate_str_bytes};
use crate::styles::{ParagraphKind, ResolvedParagraphStyle};

const MAX_FIELD_INSTR_BYTES: usize = 256;
/// How many fields that stand in one another are followed.
const MAX_OPEN_FIELDS: usize = 32;
/// The name of the field that a contents list is.
const CONTENTS_FIELD: &str = "TOC";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldKind {
    Drop,
    Hyperlink,
    Flatten,
}

/// Who put a field in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Writer,
    /// The field begins where that of a generated contents list can, in a style that the contents
    /// of the writer have too. Whether it is one is in its instruction, which can come in a later
    /// paragraph.
    Unknown,
    Quire,
}

#[derive(Debug)]
struct ActiveField {
    owner: Owner,
    instr: String,
    /// What the book does with the result, once that has started.
    result: Option<FieldKind>,
    /// The field begins in the paragraph that is being read.
    is_new: bool,
    /// A part of the field stands in the paragraph that is being read.
    is_here: bool,
}

impl ActiveField {
    fn is_generated_list(&self) -> bool {
        self.owner == Owner::Quire && names_contents(&self.instr)
    }

    /// Whether the field may be that of a generated list and has nothing yet that tells. It hides
    /// nothing until then, so one that never gets an instruction costs the book no text.
    fn is_undecided(&self) -> bool {
        self.owner != Owner::Writer && self.result.is_none() && may_name_contents(&self.instr)
    }

    /// Whether the field is one of Quire's that has no part in the paragraph that is being read. It
    /// says nothing of the text there, and stays open only so that its next part finds it and not a
    /// field of the writer's around it. A contents list goes on over all its lines and never waits.
    fn waits(&self) -> bool {
        self.owner == Owner::Quire && !self.is_here && !self.is_generated_list()
    }

    fn hides(&self) -> bool {
        !self.waits() && !self.is_undecided() && matches!(self.result, None | Some(FieldKind::Drop))
    }
}

fn is_keyword_edge(c: char) -> bool {
    c.is_ascii_whitespace() || c == '"' || c == '\\'
}

fn field_keyword(instr: &str) -> &str {
    instr
        .split(is_keyword_edge)
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

fn names_contents(instr: &str) -> bool {
    field_keyword(instr).eq_ignore_ascii_case(CONTENTS_FIELD)
}

/// Whether an instruction that starts like this can still name a contents list or another field,
/// by what comes next. The whole name is not enough: more letters can follow it.
fn may_name_contents(instr: &str) -> bool {
    let start = instr.trim_start_matches(is_keyword_edge);
    start.len() <= CONTENTS_FIELD.len()
        && CONTENTS_FIELD
            .get(..start.len())
            .is_some_and(|letters| letters.eq_ignore_ascii_case(start))
}

pub(super) fn classify_field_instr(instr: &str) -> FieldKind {
    match field_keyword(instr).to_ascii_uppercase().as_str() {
        CONTENTS_FIELD | "PAGE" | "NUMPAGES" | "PAGEREF" | "INDEX" | "TC" | "XE" => FieldKind::Drop,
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

/// Whether an element holds something that a reader of the page sees, other than its letters.
fn is_seen(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"sym"
            | b"noBreakHyphen"
            | b"ruby"
            | b"drawing"
            | b"pict"
            | b"object"
            | b"footnoteReference"
            | b"endnoteReference"
            | b"oMath"
            | b"oMathPara"
    )
}

/// Whether an element of a run parts words and shows nothing itself. The writer typed it, but it
/// makes no paragraph one of the book.
fn is_spacing(tag: &[u8]) -> bool {
    matches!(tag, b"tab" | b"ptab" | b"br" | b"cr" | b"softHyphen")
}

/// The markup around the words that the warnings count.
#[derive(Debug, Default)]
pub(super) struct Markup {
    pub(super) insertions: usize,
    pub(super) deletions: usize,
    pub(super) links: usize,
    pub(super) bidi_overrides: usize,
    pub(super) has_rtl: bool,
}

impl Markup {
    fn count(self, stats: &mut DocxStats) {
        stats.track_insertions = stats.track_insertions.saturating_add(self.insertions);
        stats.track_deletions = stats.track_deletions.saturating_add(self.deletions);
        stats.links_stripped = stats.links_stripped.saturating_add(self.links);
        stats.bidi_overrides_flattened = stats
            .bidi_overrides_flattened
            .saturating_add(self.bidi_overrides);
        stats.dir_rtl_seen |= self.has_rtl;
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
    /// A field of Quire's starts in the paragraph or runs into it.
    holds_generated_field: bool,
    /// The paragraph, one of the manuscript, has something of the writer's, whether or not the book
    /// gets it.
    holds_writers: bool,
    /// The markup since the last thing of the writer's, where a generated contents list can start.
    /// It belongs to the list if one does, and to the writer otherwise.
    held: Markup,
    /// The title of a generated contents list came last, with nothing of the book after it, so the
    /// field of the list comes next.
    follows_contents_title: bool,
}

impl OpenFields {
    /// Whether the book gets nothing of what comes next.
    pub(super) fn hides(&self) -> bool {
        self.is_hidden || self.in_generated() || self.is_hidden_by(Owner::Writer)
    }

    fn is_hidden_by(&self, owner: Owner) -> bool {
        (self.open.iter()).any(|field| field.owner == owner && field.hides())
    }

    /// Whether Quire generated what comes next.
    fn in_generated(&self) -> bool {
        match self.paragraph {
            // Quire has no field with words in a style of the manuscript, so one that is still open
            // here has lost its end.
            ParagraphKind::Manuscript => false,
            ParagraphKind::Generated { .. } => true,
            ParagraphKind::ContentsEntry => self.is_hidden_by(Owner::Quire),
        }
    }

    /// Whether the innermost field may still turn out to be that of a generated list.
    fn is_undecided(&self) -> bool {
        let innermost = (self.open.iter()).rfind(|field| field.is_undecided() || !field.waits());
        innermost.is_some_and(ActiveField::is_undecided)
    }

    /// Whether markup that comes next, outside what Quire generated, may be around a part of a field
    /// of Quire's.
    fn may_be_around_generated(&self) -> bool {
        self.paragraph == ParagraphKind::ContentsEntry
            && match self.open.last() {
                Some(field) if field.owner != Owner::Writer => true,
                // No list starts in the instruction of a field.
                Some(field) if field.result.is_none() => false,
                _ => self.follows_contents_title,
            }
    }

    /// Notes the style of the paragraph, whose runs come next.
    pub(super) fn start_runs(&mut self, paragraph: ParagraphKind) {
        self.paragraph = paragraph;
        self.holds_generated_field = self.in_generated();
    }

    /// Counts the markup that `note` adds for the warnings, unless Quire generated it.
    pub(super) fn report(&mut self, stats: &mut DocxStats, note: impl FnOnce(&mut Markup)) {
        if self.in_generated() {
            return;
        }
        note(&mut self.held);
        if !self.may_be_around_generated() {
            self.count_held(stats);
        }
    }

    /// Counts what a tracked change took out. That was the writer's, except in a field that may be
    /// that of a generated list.
    pub(super) fn report_deletion(&mut self, stats: &mut DocxStats) {
        self.report(stats, |markup| markup.deletions += 1);
        if self.paragraph != ParagraphKind::ContentsEntry || !self.is_undecided() {
            self.meet_writer(stats);
        }
    }

    fn count_held(&mut self, stats: &mut DocxStats) {
        std::mem::take(&mut self.held).count(stats);
    }

    /// Notes that something comes next that shows nothing itself: spaces, or a part of a field of the
    /// writer's. The markup before it is the writer's too, unless Quire generated it or a field that
    /// nothing has named yet will tell.
    fn meet_writers_markup(&mut self, stats: &mut DocxStats) {
        if !self.in_generated() && !self.is_undecided() {
            self.count_held(stats);
        }
    }

    /// Notes that something other than markup comes next. It is the writer's, unless Quire generated
    /// it. What Quire left open in the paragraphs before it has lost its end, which must not be
    /// taken for the end that comes next.
    fn meet_writer(&mut self, stats: &mut DocxStats) {
        if self.in_generated() {
            return;
        }
        self.holds_writers |= self.paragraph == ParagraphKind::Manuscript;
        self.keep_fields(|field| field.owner == Owner::Writer || field.is_here);
        self.count_held(stats);
    }

    /// Notes that a field of the writer's comes next. The first one of the manuscript ends a
    /// generated list that is still open: the list has lost its end, and must take neither the room
    /// of this field nor the lines after it.
    fn meet_writers_field(&mut self, stats: &mut DocxStats) {
        self.meet_writer(stats);
        if self.paragraph == ParagraphKind::Manuscript {
            self.leave_generated(stats);
        }
    }

    /// Notes the next element of a run or a paragraph.
    pub(super) fn meet_element(&mut self, tag: &[u8], stats: &mut DocxStats) {
        if is_seen(tag) {
            self.meet_writer(stats);
        } else if is_spacing(tag) {
            self.meet_writers_markup(stats);
        }
    }

    /// Notes the words that come next, and returns whether the book gets them.
    pub(super) fn takes_text(&mut self, text: &str, stats: &mut DocxStats) -> bool {
        if !text.trim().is_empty() {
            self.meet_writer(stats);
        } else if !text.is_empty() {
            self.meet_writers_markup(stats);
        }
        !self.hides()
    }

    /// Reads a `w:fldSimple` with this instruction, and returns whether the book leaves it out.
    pub(super) fn omits_simple_field(&mut self, instr: &str, stats: &mut DocxStats) -> bool {
        let kind = classify_field_instr(instr);
        if !self.in_generated() {
            self.meet_writers_field(stats);
            count_field(kind, stats);
        }
        kind == FieldKind::Drop
    }

    /// Follows a `w:fldChar`.
    pub(super) fn follow(
        &mut self,
        e: &BytesStart<'_>,
        stats: &mut DocxStats,
    ) -> Result<(), ImportError> {
        match attr_value(e, b"fldCharType")?.as_deref() {
            Some("begin") => self.begin(stats),
            Some("separate") => self.separate(stats),
            Some("end") => self.end(stats),
            _ => {}
        }
        Ok(())
    }

    fn begin(&mut self, stats: &mut DocxStats) {
        let owner = if self.in_generated() {
            Owner::Quire
        } else if self.paragraph == ParagraphKind::ContentsEntry && self.follows_contents_title {
            Owner::Unknown
        } else {
            self.meet_writers_field(stats);
            Owner::Writer
        };
        let is_full = |fields: &Self| fields.past_limit > 0 || fields.open.len() == MAX_OPEN_FIELDS;
        if is_full(self) {
            self.drop_waiting();
        }
        if is_full(self) {
            self.past_limit += 1;
            return;
        }
        self.open.push(ActiveField {
            owner,
            instr: String::new(),
            result: None,
            is_new: true,
            is_here: true,
        });
    }

    fn separate(&mut self, stats: &mut DocxStats) {
        self.pass_over_waiting(false);
        if self.past_limit > 0 {
            return;
        }
        if let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) {
            let kind = classify_field_instr(&top.instr);
            top.result = Some(kind);
            top.is_here = true;
            if self.settle_owner(stats) == Owner::Writer {
                count_field(kind, stats);
            }
        }
    }

    fn end(&mut self, stats: &mut DocxStats) {
        self.pass_over_waiting(true);
        if self.past_limit > 0 {
            self.past_limit -= 1;
            return;
        }
        let owner = self.settle_owner(stats);
        if let Some(ended) = self.open.pop()
            && owner == Owner::Writer
            && ended.result.is_none()
            && !ended.instr.is_empty()
        {
            count_field(classify_field_instr(&ended.instr), stats);
        }
    }

    /// Reads the text of a `w:instrText`.
    pub(super) fn read_instr(&mut self, text: &str, stats: &mut DocxStats) {
        self.pass_over_waiting(false);
        if self.past_limit > 0 {
            return;
        }
        let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) else {
            return;
        };
        push_instr(&mut top.instr, text);
        top.is_here = true;
        if !top.is_undecided() {
            self.settle_owner(stats);
        }
    }

    /// Drops the innermost fields that wait where the next part of a field, its end or one before it,
    /// cannot be theirs, or can be that of the writer's field around them. The writer's comes first:
    /// without its end it would stay open over the rest of the text. Only an end in a line of a
    /// contents list is taken for that of a field of Quire's, since Word sets such lines anew.
    fn pass_over_waiting(&mut self, is_end: bool) {
        let in_manuscript = self.paragraph == ParagraphKind::Manuscript;
        if self.past_limit > 0 && !in_manuscript
            || self.open.iter().any(ActiveField::is_generated_list)
        {
            return;
        }
        let may_be_writers = if is_end {
            in_manuscript
        } else {
            !matches!(self.paragraph, ParagraphKind::Generated { .. })
        };
        // A field with a result has nothing left but its end.
        let can_have_it = |field: &ActiveField| is_end || field.result.is_none();
        let around = self.open.iter().rfind(|field| !field.waits());
        let is_writers = may_be_writers && around.is_some_and(can_have_it);
        while (self.open.last())
            .is_some_and(|field| field.waits() && (is_writers || !can_have_it(field)))
        {
            self.open.pop();
            self.past_limit = 0;
        }
    }

    /// Settles who put the innermost field in the file, now that its instruction tells, and returns
    /// that. What Quire generated has fields of other kinds too.
    fn settle_owner(&mut self, stats: &mut DocxStats) -> Owner {
        let Some(top) = self.open.last_mut() else {
            return Owner::Writer;
        };
        if top.owner == Owner::Writer {
            self.meet_writers_markup(stats);
            return Owner::Writer;
        }
        let is_list = names_contents(&top.instr);
        let in_generated_paragraph = matches!(self.paragraph, ParagraphKind::Generated { .. });
        if top.owner == Owner::Unknown && !is_list && !in_generated_paragraph {
            top.owner = Owner::Writer;
            self.meet_writers_field(stats);
            return Owner::Writer;
        }
        top.owner = Owner::Quire;
        self.holds_generated_field = true;
        if is_list {
            self.follows_contents_title = false;
        }
        // The markup came around the start of this field, or in its instruction.
        if is_list || self.paragraph == ParagraphKind::ContentsEntry {
            self.held = Markup::default();
        }
        Owner::Quire
    }

    /// Ends the paragraph and returns whether Quire generated it. `has_content` tells whether the
    /// paragraph gives the book more than spaces, and `ends_section` whether a section ends in it.
    ///
    /// A generated contents list that lost the end of its field ends with its section, or with the
    /// first thing of the writer's in the manuscript, so it can never take in the text after it. An
    /// empty paragraph between its lines does not end it. Any other field of Quire's that is still
    /// open hides nothing after the paragraph, and waits.
    pub(super) fn end_paragraph(
        &mut self,
        has_content: bool,
        style: &ResolvedParagraphStyle,
        ends_section: bool,
        stats: &mut DocxStats,
    ) -> bool {
        let opens_writers_field =
            (self.open.iter()).any(|field| field.is_new && field.owner == Owner::Writer);
        for field in &mut self.open {
            (field.is_new, field.is_here) = (false, false);
        }
        let paragraph = std::mem::take(&mut self.paragraph);
        let holds_generated_field = std::mem::take(&mut self.holds_generated_field);
        let holds_writers = std::mem::take(&mut self.holds_writers);
        let is_generated = match paragraph {
            ParagraphKind::Manuscript => false,
            ParagraphKind::ContentsEntry => {
                (holds_generated_field || self.is_undecided()) && !has_content
            }
            ParagraphKind::Generated { .. } => true,
        };
        let is_of_the_book = !is_generated
            && (has_content
                || holds_writers
                || opens_writers_field
                || style.names_manuscript_part());
        let is_contents_title = paragraph
            == ParagraphKind::Generated {
                is_contents_title: true,
            };
        if is_of_the_book && paragraph == ParagraphKind::Manuscript {
            self.leave_generated(stats);
        } else if ends_section {
            let mut in_list = false;
            self.keep_fields(|field| {
                in_list |= field.is_generated_list();
                field.owner == Owner::Writer || field.owner == Owner::Quire && !in_list
            });
            self.count_held(stats);
        } else if is_contents_title || !self.is_undecided() {
            // Nothing above the title is around the start of the list below it.
            self.count_held(stats);
        }
        self.follows_contents_title =
            (is_contents_title || self.follows_contents_title && !is_of_the_book) && !ends_section;
        is_generated
    }

    /// Starts a table cell, which has fields of its own, and returns the fields around it. A
    /// generated contents list that comes before the table ends there.
    pub(crate) fn enter_cell(&mut self, stats: &mut DocxStats) -> Self {
        self.leave_generated(stats);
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
        self.leave_generated(stats);
        for _ in self.open.iter().filter(|field| field.result.is_none()) {
            count_field(FieldKind::Drop, stats);
        }
        if self.open.iter().any(ActiveField::hides) {
            warnings.push_structured_summary(StructuredWarning::general(format!(
                "{}: unterminated Word field; the text it hid was omitted",
                short_path(part_path)
            )));
        }
    }

    /// Leaves what Quire generated behind: the list that is still open, and any field that nothing
    /// has made one yet.
    fn leave_generated(&mut self, stats: &mut DocxStats) {
        self.keep_fields(|field| field.owner == Owner::Writer);
        self.follows_contents_title = false;
        self.count_held(stats);
    }

    /// Closes the fields that wait, apart from those in a contents list.
    fn drop_waiting(&mut self) {
        let mut in_list = false;
        self.keep_fields(|field| {
            in_list |= field.is_generated_list();
            in_list || !field.waits()
        });
    }

    /// Closes the fields that `is_kept` does not keep. Those past the limit stand in the innermost
    /// one and close with it.
    fn keep_fields(&mut self, mut is_kept: impl FnMut(&ActiveField) -> bool) {
        let mut keeps_innermost = true;
        self.open.retain(|field| {
            keeps_innermost = is_kept(field);
            keeps_innermost
        });
        if !keeps_innermost {
            self.past_limit = 0;
        }
    }
}
