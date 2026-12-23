use quick_xml::events::BytesStart;
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportWarningLog, short_path};

use super::DocxStats;
use crate::opc::{attr_value, truncate_str_bytes};
use crate::styles::{ParagraphKind, ResolvedParagraphStyle};

const MAX_FIELD_INSTR_BYTES: usize = 256;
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
    /// The number of the paragraph that the field begins in.
    began_in: usize,
    /// The number of the last paragraph with a part of the field itself, not only of one inside it.
    seen_in: usize,
    around: Around,
}

impl ActiveField {
    /// Whether the field may be that of a generated list and has nothing yet that tells. It hides
    /// nothing until then, so one that never gets an instruction costs the book no text.
    fn is_undecided(&self) -> bool {
        self.owner != Owner::Writer && self.result.is_none() && may_name_contents(&self.instr)
    }

    fn is_generated_list(&self) -> bool {
        self.owner == Owner::Quire && !self.is_undecided() && names_contents(&self.instr)
    }
}

/// What the fields that a place stands in mean for it. A part of a field always belongs to the
/// innermost one, so the fields around that one stay as they are and it can keep this for them. That
/// way nothing takes longer the deeper the fields nest, and no limit has to break them apart.
#[derive(Debug, Clone, Copy, Default)]
struct Around {
    /// Where the innermost field of the writer's is among the open ones.
    writers: Option<usize>,
    /// The same for the innermost field of any other owner.
    generated: Option<usize>,
    /// The same for the innermost generated contents list.
    list: Option<usize>,
    /// A field of the writer's hides what is in it.
    writer_hides: bool,
    /// Once the fields of Quire's that lost their end are gone, the innermost field that is left has
    /// no result yet.
    takes_instr: bool,
}

impl Around {
    /// The same for a place in `field` too, which is at `index` among the open ones.
    fn and(mut self, field: &ActiveField, index: usize) -> Self {
        let has_no_result = field.result.is_none();
        if field.owner == Owner::Writer {
            self.writers = Some(index);
            self.writer_hides |= matches!(field.result, None | Some(FieldKind::Drop));
            self.takes_instr = has_no_result;
        } else {
            self.generated = Some(index);
            self.takes_instr |= has_no_result;
            if field.is_generated_list() {
                self.list = Some(index);
            }
        }
        self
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
#[derive(Debug, Default, PartialEq, Eq)]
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
///
/// Whose text a place holds is one question, and which field an end belongs to is another. A field of
/// Quire's that says nothing of the text any more still keeps its place among the open ones, over
/// generated paragraphs and lines of contents alike, so that its end does not close a field of the
/// writer's around it. It closes without one where the manuscript goes on, or where the next part of
/// a field can only be that of one around it.
#[derive(Default)]
pub(crate) struct OpenFields {
    open: Vec<ActiveField>,
    /// The text stands in a field around it that hides it.
    is_hidden: bool,
    paragraph: ParagraphKind,
    /// The number of the paragraph that is being read, or of the next one.
    number: usize,
    /// A field of Quire's without a part in this paragraph or a later one says nothing of what comes
    /// next, and does not wait to become a contents list. A part that still comes changes that.
    heard_from: usize,
    /// A field of Quire's starts in the paragraph or runs into it.
    holds_generated_field: bool,
    /// The paragraph, one of the manuscript, has something of the writer's, whether or not the book
    /// gets it.
    holds_writers: bool,
    /// The markup since the last thing of the writer's, where a generated contents list can start.
    /// It belongs to the list if one does, and to the writer otherwise.
    held: Markup,
    /// The number of the paragraph with the first of `held`.
    held_from: usize,
    /// The number of the paragraph with the title of a generated contents list, if that came last,
    /// with nothing of the book after it. The field of the list comes next.
    contents_title: Option<usize>,
}

impl OpenFields {
    /// Whether the book gets nothing of what comes next.
    pub(super) fn hides(&self) -> bool {
        self.is_hidden || self.in_generated() || self.around().writer_hides
    }

    /// What the open fields mean for what comes next.
    fn around(&self) -> Around {
        match self.open.last() {
            Some(innermost) => innermost.around.and(innermost, self.open.len() - 1),
            None => Around::default(),
        }
    }

    /// Whether Quire generated what comes next.
    fn in_generated(&self) -> bool {
        match self.paragraph {
            // Quire has no field with words in a style of the manuscript, so one that is still open
            // here has lost its end.
            ParagraphKind::Manuscript => false,
            ParagraphKind::Generated { .. } => true,
            ParagraphKind::ContentsEntry => self.in_list() || self.is_line_of_field(),
        }
    }

    fn is_heard(&self, field: &ActiveField) -> bool {
        field.seen_in >= self.heard_from
    }

    /// Whether a generated contents list goes on here. It does over all its lines, whatever they
    /// hold.
    fn in_list(&self) -> bool {
        (self.around().list).is_some_and(|index| self.is_heard(&self.open[index]))
    }

    /// Whether a line of contents goes on with the innermost field of Quire's. One that has no part
    /// of the field yet can be one of the writer's, after a field that lost its end. Inside a field
    /// of the writer's the line belongs to the innermost field, as any other text there does.
    fn is_line_of_field(&self) -> bool {
        (self.around().generated).is_some_and(|index| {
            let field = &self.open[index];
            let is_here = field.seen_in == self.number;
            field.owner == Owner::Quire
                && (is_here || field.around.writers.is_some() && self.is_heard(field))
        })
    }

    /// Whether the innermost field may still turn out to be that of a generated list. The list under
    /// a title has a field of its own, so one from above does not wait to become it.
    fn is_undecided(&self) -> bool {
        (self.open.last()).is_some_and(|field| {
            let is_below_title = self.contents_title < Some(field.seen_in);
            field.is_undecided() && self.is_heard(field) && is_below_title
        })
    }

    /// Whether markup that comes next, outside what Quire generated, may be around a part of a field
    /// of Quire's.
    fn may_be_around_generated(&self) -> bool {
        self.paragraph == ParagraphKind::ContentsEntry
            && match self.open.last() {
                Some(field) if field.owner != Owner::Writer => true,
                // No list starts in the instruction of a field.
                Some(field) if field.result.is_none() => false,
                _ => self.contents_title.is_some(),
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
        if self.held == Markup::default() {
            self.held_from = self.number;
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
    /// it. In the manuscript, what Quire left open in the paragraphs before it has lost its end,
    /// which must not be taken for the end that comes next. A line of contents only shows that the
    /// markup after it is not around the start of a list.
    fn meet_writer(&mut self, stats: &mut DocxStats) {
        if self.in_generated() {
            return;
        }
        if self.paragraph == ParagraphKind::Manuscript {
            self.holds_writers = true;
            let number = self.number;
            self.close_generated(|field| field.seen_in < number);
        } else {
            self.heard_from = self.number;
        }
        self.count_held(stats);
    }

    /// Notes that a field of the writer's comes next. The first one of the manuscript ends a
    /// generated list that is still open: the list has lost its end, and must not take in the lines
    /// after this field.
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
        } else if self.paragraph == ParagraphKind::ContentsEntry && self.contents_title.is_some() {
            Owner::Unknown
        } else {
            self.meet_writers_field(stats);
            Owner::Writer
        };
        self.open.push(ActiveField {
            owner,
            instr: String::new(),
            result: None,
            began_in: self.number,
            seen_in: self.number,
            around: self.around(),
        });
    }

    fn separate(&mut self, stats: &mut DocxStats) {
        self.pass_over_broken(false);
        if let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) {
            let kind = classify_field_instr(&top.instr);
            top.result = Some(kind);
            top.seen_in = self.number;
            if self.settle_owner(stats) == Owner::Writer {
                count_field(kind, stats);
            }
        }
    }

    fn end(&mut self, stats: &mut DocxStats) {
        self.pass_over_broken(true);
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
        self.pass_over_broken(false);
        let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) else {
            return;
        };
        push_instr(&mut top.instr, text);
        top.seen_in = self.number;
        if !top.is_undecided() {
            self.settle_owner(stats);
        }
    }

    /// Closes the innermost fields of Quire's that show here that they lost their end, before the
    /// next part of a field, its end or one before it, is taken for theirs.
    ///
    /// Generated paragraphs and lines of contents can hold any part of such a field, since Word sets
    /// those lines anew, so there it only shows when a field with a result gets a part that comes
    /// before one, and a field around it lacks that part. In the manuscript a part is that of the
    /// writer's field around it, if that can have it: without its end, that field would stay open over
    /// the rest of the text. A contents list that goes on keeps every part.
    fn pass_over_broken(&mut self, is_end: bool) {
        if self.in_list() {
            return;
        }
        let in_manuscript = self.paragraph == ParagraphKind::Manuscript;
        while let Some(top) = self.open.last()
            && top.owner != Owner::Writer
            && top.seen_in < self.number
        {
            let can_have_it = |field: &ActiveField| is_end || field.result.is_none();
            let writers = top.around.writers.map(|index| &self.open[index]);
            let is_writers = in_manuscript && writers.is_some_and(can_have_it);
            if !is_writers && (can_have_it(top) || !top.around.takes_instr) {
                break;
            }
            self.open.pop();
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
            self.contents_title = None;
        }
        // The markup came around a part of this field, unless a field before it held the markup.
        if is_list || self.held_from >= top.began_in {
            self.held = Markup::default();
        }
        Owner::Quire
    }

    /// Ends the paragraph and returns whether Quire generated it. `has_content` tells whether the
    /// paragraph gives the book more than spaces, and `ends_section` whether a section ends in it.
    ///
    /// A generated contents list that lost the end of its field stops with its section, or with the
    /// first thing of the writer's in the manuscript, so it can never take in the text after it. An
    /// empty paragraph between its lines does not stop it. The title of a list stops whatever Quire
    /// left open above it.
    pub(super) fn end_paragraph(
        &mut self,
        has_content: bool,
        style: &ResolvedParagraphStyle,
        ends_section: bool,
        stats: &mut DocxStats,
    ) -> bool {
        let number = self.number;
        self.number += 1;
        let opens_writers_field =
            (self.around().writers).is_some_and(|index| self.open[index].began_in == number);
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
        } else {
            if is_contents_title {
                self.heard_from = number;
            }
            if ends_section {
                self.stop_list();
            }
            // Nothing above the title is around the start of the list below it.
            if is_contents_title || !self.is_undecided() {
                self.count_held(stats);
            }
        }
        if ends_section || is_of_the_book {
            self.contents_title = None;
        } else if is_contents_title {
            self.contents_title = Some(number);
        }
        is_generated
    }

    /// Stops a generated contents list, and a field that may still turn out to be one, before the
    /// paragraph that comes next.
    fn stop_list(&mut self) {
        if self.in_list() || self.is_undecided() {
            self.heard_from = self.number;
        }
    }

    /// Starts a table cell, which has fields of its own, and returns the fields around it. A
    /// generated contents list that comes before the table stops there.
    pub(crate) fn enter_cell(&mut self, stats: &mut DocxStats) -> Self {
        self.stop_list();
        self.contents_title = None;
        self.count_held(stats);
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
        if self.around().writer_hides {
            warnings.push_structured_summary(StructuredWarning::general(format!(
                "{}: unterminated Word field; the text it hid was omitted",
                short_path(part_path)
            )));
        }
    }

    /// Leaves what Quire generated behind: the list that is still open, and any field that nothing
    /// has made one yet.
    fn leave_generated(&mut self, stats: &mut DocxStats) {
        self.close_generated(|_| true);
        self.contents_title = None;
        self.count_held(stats);
    }

    /// Closes the fields that lost their end, wherever they are among the open ones. Those of the
    /// writer's stay.
    fn close_generated(&mut self, has_lost_its_end: impl Fn(&ActiveField) -> bool) {
        let mut kept = Vec::new();
        while self.around().generated.is_some()
            && let Some(field) = self.open.pop()
        {
            if field.owner == Owner::Writer || !has_lost_its_end(&field) {
                kept.push(field);
            }
        }
        while let Some(mut field) = kept.pop() {
            field.around = self.around();
            self.open.push(field);
        }
    }
}
