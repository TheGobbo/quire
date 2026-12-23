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

    fn hides(&self) -> bool {
        !self.is_undecided() && matches!(self.result, None | Some(FieldKind::Drop))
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

/// Whether an instruction that starts like this lacks only its next letters to name a contents
/// list.
fn may_name_contents(instr: &str) -> bool {
    let start = instr.trim_start_matches(is_keyword_edge);
    start.len() < CONTENTS_FIELD.len()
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
        self.is_hidden
            || match self.paragraph {
                // Quire has no field with words in a style of the manuscript, so one that is still
                // open here has lost its end.
                ParagraphKind::Manuscript => self
                    .open
                    .iter()
                    .any(|field| field.owner == Owner::Writer && field.hides()),
                ParagraphKind::ContentsEntry => self.open.iter().any(ActiveField::hides),
                ParagraphKind::Generated { .. } => true,
            }
    }

    /// Whether Quire generated what comes next.
    fn in_generated(&self) -> bool {
        match self.paragraph {
            ParagraphKind::Manuscript => false,
            ParagraphKind::Generated { .. } => true,
            ParagraphKind::ContentsEntry => self
                .open
                .iter()
                .any(|field| field.owner == Owner::Quire && field.hides()),
        }
    }

    /// Whether the innermost field may still turn out to be that of a generated list.
    fn is_undecided(&self) -> bool {
        self.open.last().is_some_and(ActiveField::is_undecided)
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
        let may_start_list = self.paragraph == ParagraphKind::ContentsEntry
            && (self.follows_contents_title || self.is_undecided());
        if !may_start_list {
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

    /// Notes that something other than markup comes next. It is the writer's, unless Quire generated
    /// it.
    fn meet_writer(&mut self, stats: &mut DocxStats) {
        if !self.in_generated() {
            self.holds_writers |= self.paragraph == ParagraphKind::Manuscript;
            self.count_held(stats);
        }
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
        }
    }

    /// Notes the words that come next, and returns whether the book gets them.
    pub(super) fn takes_text(&mut self, text: &str, stats: &mut DocxStats) -> bool {
        if !text.trim().is_empty() {
            self.meet_writer(stats);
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
            Some("separate") if self.past_limit == 0 => {
                if let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) {
                    let kind = classify_field_instr(&top.instr);
                    top.result = Some(kind);
                    if self.settle_owner(stats) == Owner::Writer {
                        count_field(kind, stats);
                    }
                }
            }
            Some("end") if self.past_limit > 0 => self.past_limit -= 1,
            Some("end") if !self.open.is_empty() => {
                let owner = self.settle_owner(stats);
                if let Some(ended) = self.open.pop()
                    && owner == Owner::Writer
                    && ended.result.is_none()
                    && !ended.instr.is_empty()
                {
                    count_field(classify_field_instr(&ended.instr), stats);
                }
            }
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
        if self.past_limit > 0 || self.open.len() == MAX_OPEN_FIELDS {
            self.past_limit += 1;
            return;
        }
        self.open.push(ActiveField {
            owner,
            instr: String::new(),
            result: None,
            is_new: true,
        });
    }

    /// Reads the text of a `w:instrText`.
    pub(super) fn read_instr(&mut self, text: &str, stats: &mut DocxStats) {
        if self.past_limit > 0 {
            return;
        }
        let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) else {
            return;
        };
        push_instr(&mut top.instr, text);
        if !top.is_undecided() {
            self.settle_owner(stats);
        }
    }

    /// Settles who put the innermost field in the file, now that its instruction tells, and returns
    /// that. What Quire generated has fields of other kinds too.
    fn settle_owner(&mut self, stats: &mut DocxStats) -> Owner {
        let Some(top) = self.open.last_mut() else {
            return Owner::Writer;
        };
        let is_list = top.owner != Owner::Writer && names_contents(&top.instr);
        if is_list {
            top.owner = Owner::Quire;
            self.follows_contents_title = false;
        } else if top.owner == Owner::Unknown {
            top.owner = match self.paragraph {
                ParagraphKind::Generated { .. } => Owner::Quire,
                _ => Owner::Writer,
            };
            if top.owner == Owner::Writer {
                self.meet_writers_field(stats);
                return Owner::Writer;
            }
        }
        let owner = top.owner;
        if owner == Owner::Quire {
            self.holds_generated_field = true;
            // The markup came around the start of this field, or in its instruction.
            if is_list || self.paragraph == ParagraphKind::ContentsEntry {
                self.held = Markup::default();
            }
        }
        owner
    }

    /// Ends the paragraph and returns whether Quire generated it. `has_content` tells whether the
    /// paragraph gives the book more than spaces, and `ends_section` whether a section ends in it.
    ///
    /// A generated contents list that lost the end of its field ends with its section, or with the
    /// first thing of the writer's in the manuscript, so it can never take in the text after it. An
    /// empty paragraph between its lines does not end it.
    pub(super) fn end_paragraph(
        &mut self,
        has_content: bool,
        style: &ResolvedParagraphStyle,
        ends_section: bool,
        stats: &mut DocxStats,
    ) -> bool {
        // Any other field of Quire's that is still open has lost its end.
        let mut in_list = false;
        self.keep_fields(|field| {
            in_list |= field.is_generated_list();
            in_list || field.owner != Owner::Quire || field.is_undecided()
        });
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
        let opens_writers_field =
            (self.open.iter()).any(|field| field.is_new && field.owner == Owner::Writer);
        for field in &mut self.open {
            field.is_new = false;
        }
        let is_of_the_book = !is_generated
            && (has_content
                || holds_writers
                || opens_writers_field
                || style.names_manuscript_part());
        let follows_contents_title = match paragraph {
            ParagraphKind::Generated {
                is_contents_title: true,
            } => true,
            _ => self.follows_contents_title && !is_of_the_book,
        };
        if ends_section || is_of_the_book && paragraph == ParagraphKind::Manuscript {
            self.leave_generated(stats);
        } else if !self.is_undecided() {
            self.count_held(stats);
        }
        self.follows_contents_title = follows_contents_title && !ends_section;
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
