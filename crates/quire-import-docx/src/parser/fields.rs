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
    /// paragraph. One that comes in a generated paragraph is Quire's, whatever it names.
    Unknown,
    Quire,
}

/// A part that a field has after its beginning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Instruction,
    Separator,
    End,
}

/// What is left of Quire's fields that were closed without their end. The paragraphs of Quire's that
/// follow can still have it.
#[derive(Debug, Clone, Copy, Default)]
struct Retired {
    /// One for each of the fields.
    ends: usize,
    /// One for each that had no result yet. Only such a field can have more of its instruction too.
    separators: usize,
}

impl Retired {
    fn add(&mut self, other: Self) {
        self.ends += other.ends;
        self.separators += other.separators;
    }

    /// Notes that one of the parts came. The end is the last one of its field.
    fn pass(&mut self, part: Part) {
        match part {
            Part::Instruction => {}
            Part::Separator => self.separators = self.separators.saturating_sub(1),
            Part::End => {
                self.ends = self.ends.saturating_sub(1);
                self.separators = self.separators.min(self.ends);
            }
        }
    }
}

#[derive(Debug)]
struct ActiveField {
    owner: Owner,
    instr: String,
    /// `true` if `push_instr` had to drop trailing bytes at `MAX_FIELD_INSTR_BYTES`.
    instr_truncated: bool,
    /// What the book does with the result, once that has started.
    result: Option<FieldKind>,
    /// The number of the paragraph that the field begins in.
    began_in: usize,
    /// Unique monotonic ID of this field within the current `OpenFields` instance.
    field_id: usize,
    /// The number of the last paragraph with a part of the field itself, not only of one inside it.
    seen_in: usize,
    /// What can still come, while this field is the innermost one, of those of Quire's that are closed.
    retired_generated: Retired,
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

    /// Whether the field is the writer's if its name is whole now. One without any name can still be a
    /// list that lost its end.
    fn has_writers_name(&self) -> bool {
        self.owner == Owner::Unknown && !self.instr.is_empty() && !names_contents(&self.instr)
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
    /// The same for the innermost field that may be the writer's or Quire's.
    unknown: Option<usize>,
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
            if field.owner == Owner::Unknown {
                self.unknown = Some(index);
            }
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

/// Tokenizes a Word TOC field instruction into whitespace-separated tokens while keeping double-quoted
/// arguments intact (returning `None` if an unclosed quote leaves the grammar malformed).
fn tokenize_toc_switches(instr: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let bytes = instr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut in_quotes = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' {
                in_quotes = !in_quotes;
                i += 1;
            } else if b == b'\\' && in_quotes && i + 1 < bytes.len() {
                i += 2;
            } else if !in_quotes && b.is_ascii_whitespace() {
                break;
            } else {
                i += 1;
            }
        }
        if in_quotes {
            return None;
        }
        out.push(&instr[start..i]);
    }
    Some(out)
}

/// Validates that a completed `TOC` instruction matches Quire's generated split-Contents grammar:
/// only switches emitted by Quire (`\f <expected_table>`, `\h`, `\z`, `\u`, plus `\n` when
/// `require_omit_pages` is true) are permitted. Any unrelated writer switch (such as `\o`, `\t`,
/// `\c`, or a different `\f` table identifier) disqualifies the field.
fn matches_split_toc_half(instr: &str, expected_table: &str, require_omit_pages: bool) -> bool {
    let Some(tokens) = tokenize_toc_switches(instr) else {
        return false;
    };
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    if !first.eq_ignore_ascii_case(CONTENTS_FIELD) {
        return false;
    }
    let mut has_expected_table = false;
    let mut has_omit_pages = false;
    let mut i = 0;
    while i < rest.len() {
        let tok = rest[i];
        if tok.eq_ignore_ascii_case("\\f") {
            let Some(&arg) = rest.get(i + 1) else {
                return false;
            };
            if arg.trim_matches('"') != expected_table {
                return false;
            }
            has_expected_table = true;
            i += 2;
        } else if let Some(joined) = tok.strip_prefix("\\f").or_else(|| tok.strip_prefix("\\F")) {
            if joined.trim_matches('"') != expected_table {
                return false;
            }
            has_expected_table = true;
            i += 1;
        } else if tok.eq_ignore_ascii_case("\\h")
            || tok.eq_ignore_ascii_case("\\z")
            || tok.eq_ignore_ascii_case("\\u")
        {
            i += 1;
        } else if require_omit_pages && tok.eq_ignore_ascii_case("\\n") {
            has_omit_pages = true;
            i += 1;
        } else {
            return false;
        }
    }
    has_expected_table && (!require_omit_pages || has_omit_pages)
}

/// Whether `instr` is the first half (`TOC \f P ... \n`) of Quire's split Contents, which pairs
/// with one immediately following `TOC \f C` field under the same `QuireGeneratedToc` heading.
fn is_pre_anchor_split_toc(instr: &str) -> bool {
    matches_split_toc_half(instr, "P", true)
}

/// Whether a completed `instr` matches the second half (`TOC \f C ...`) of Quire's split Contents.
fn is_post_anchor_split_toc(instr: &str) -> bool {
    matches_split_toc_half(instr, "C", false)
}

/// Whether `field` holds an untruncated first half (`TOC \f P ... \n`) of Quire's split Contents.
fn field_is_pre_anchor_split_toc(field: &ActiveField) -> bool {
    !field.instr_truncated && is_pre_anchor_split_toc(&field.instr)
}

/// Whether `field` holds an untruncated second half (`TOC \f C ...`) of Quire's split Contents.
fn field_is_post_anchor_split_toc(field: &ActiveField) -> bool {
    !field.instr_truncated && is_post_anchor_split_toc(&field.instr)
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
/// Returns `true` if any input bytes had to be dropped at `MAX_FIELD_INSTR_BYTES`.
fn push_instr(instr: &mut String, text: &str) -> bool {
    let text = if instr.is_empty() {
        text.trim_ascii_start()
    } else {
        text
    };
    let room = MAX_FIELD_INSTR_BYTES.saturating_sub(instr.len());
    let kept = truncate_str_bytes(text, room);
    instr.push_str(kept);
    kept.len() < text.len()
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
    fn add(&mut self, other: Self) {
        self.insertions += other.insertions;
        self.deletions += other.deletions;
        self.links += other.links;
        self.bidi_overrides += other.bidi_overrides;
        self.has_rtl |= other.has_rtl;
    }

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

/// The markup where a generated contents list can start or go on, which is counted once it turns out
/// to be the writer's.
#[derive(Debug, Default)]
struct HeldMarkup {
    /// Since the last thing that came, so around the next one.
    next: Markup,
    /// Around spaces and deletions in this paragraph, since the last part of a field in it.
    beside: Markup,
    /// Up to the last part of a field that nothing has named yet. It belongs to the list if the field
    /// is one, and to the writer otherwise.
    of_field: Markup,
    /// The number of the paragraph with the first of `of_field`.
    field_from: usize,
}

impl HeldMarkup {
    /// Notes a space or a deletion. The markup so far is around that, and not around what comes next.
    fn pass(&mut self) {
        self.beside.add(std::mem::take(&mut self.next));
    }

    /// Leaves the markup of the paragraph with this number to a field that has a part in it.
    fn give_to_field(&mut self, paragraph: usize) {
        if self.of_field == Markup::default() {
            self.field_from = paragraph;
        }
        self.pass();
        self.of_field.add(std::mem::take(&mut self.beside));
    }

    /// Counts the markup since the last part of a field in the paragraph.
    fn count_beside(&mut self, stats: &mut DocxStats) {
        self.pass();
        std::mem::take(&mut self.beside).count(stats);
    }

    fn count(&mut self, stats: &mut DocxStats) {
        self.count_beside(stats);
        std::mem::take(&mut self.of_field).count(stats);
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
/// A generated paragraph goes on with any field of Quire's that is open. A line in one of Word's
/// contents styles goes on only with
///
/// - a contents list and every field in it, up to the end of the list, the title of the next one, the
///   end of the section or a table, and
/// - a field whose instruction does not tell yet what it is, if more of that instruction comes. What
///   comes after that in the same paragraph is in the field too.
///
/// Any other field of Quire's from an earlier paragraph, such as a page number, says nothing of the
/// text in that line. It keeps its place among the open ones for an end that comes first, and for a
/// separator that nothing else can have, so that these do not go to a field of the writer's around it.
/// It has lost its end, and closes without one, where the line or the manuscript has something of the
/// writer's, or a part that the field of the writer's around it still lacks. What a generated
/// paragraph has of it after that is no part of the writer's field either.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum SplitTocState {
    #[default]
    None,
    /// Immediately under a `QuireGeneratedToc` heading, ready to recognize a split `TOC \f P \n`.
    Ready,
    /// The first half (`TOC \f P \n`) with this `field_id` is open.
    First(usize),
    /// The first half (`TOC \f P \n`) ended; only a matching companion `TOC \f C` field
    /// (without `\o` or another table id) qualifies as generated.
    ExpectSecond,
}

#[derive(Default)]
pub(crate) struct OpenFields {
    open: Vec<ActiveField>,
    /// Monotonic counter assigning a unique `field_id` to each `ActiveField`.
    next_field_id: usize,
    /// The text stands in a field around it that hides it.
    is_hidden: bool,
    paragraph: ParagraphKind,
    /// The number of the paragraph that is being read, or of the next one.
    number: usize,
    /// A field of Quire's without a part in this paragraph or a later one says nothing of what comes
    /// next, and does not wait to become a contents list. A part that still comes changes that.
    heard_from: usize,
    /// The number of the last paragraph with the title of a generated contents list. The list under it
    /// has a field of its own, so one from above the title says nothing of what comes below, wherever
    /// its other parts are.
    title: Option<usize>,
    /// That title came last, with nothing of the book after it. The field of the list comes next.
    follows_title: bool,
    /// Tracks Quire's two-field split Contents (`TOC \f P \n` followed by one `TOC \f C`) so Word's
    /// rewrite to `TOC1` strips both fields cleanly without accepting any third writer `TOC`.
    split_toc: SplitTocState,
    /// A field of Quire's starts in the paragraph or runs into it.
    holds_generated_field: bool,
    /// The paragraph, one of the manuscript, has something of the writer's, whether or not the book
    /// gets it.
    holds_writers: bool,
    /// The fields that Quire left open above the paragraph are closed. All that open in it have a part
    /// here, so it never has to look for more, however much text it has and however often its style
    /// changes.
    has_closed_broken: bool,
    /// The markup since the last thing of the writer's, where a generated contents list can start.
    held: HeldMarkup,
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

    /// Whether the paragraph is one that Quire generated, in a style of its own.
    fn in_generated_paragraph(&self) -> bool {
        matches!(self.paragraph, ParagraphKind::Generated { .. })
    }

    fn is_heard(&self, field: &ActiveField) -> bool {
        field.seen_in >= self.heard_from && Some(field.began_in) >= self.title
    }

    /// Whether a generated contents list goes on here. It does over all its lines, whatever they
    /// hold.
    fn in_list(&self) -> bool {
        (self.around().list).is_some_and(|index| self.is_heard(&self.open[index]))
    }

    /// Whether a line of contents has a part of the innermost field of Quire's. Without one it can be
    /// a line of the writer's, after a field that lost its end.
    fn is_line_of_field(&self) -> bool {
        (self.around().generated).is_some_and(|index| {
            let field = &self.open[index];
            field.owner == Owner::Quire && field.seen_in == self.number
        })
    }

    /// Whether `field` has not yet accumulated enough instruction text to decide ownership.
    /// While expecting the companion half of a split Contents, any `TOC`-prefixed instruction
    /// stays undecided until `separate` or `end` so arbitrary `<w:instrText>` fragmentation never
    /// commits ownership prematurely.
    fn field_is_undecided(&self, field: &ActiveField) -> bool {
        if field.is_undecided() {
            return true;
        }
        self.split_toc == SplitTocState::ExpectSecond
            && field.owner == Owner::Unknown
            && field.result.is_none()
            && (may_name_contents(&field.instr) || names_contents(&field.instr))
    }

    /// Whether `field` has already proved a non-generated writer instruction if its instruction
    /// ends now.
    fn field_has_writers_name(&self, field: &ActiveField) -> bool {
        if field.has_writers_name() {
            return true;
        }
        self.split_toc == SplitTocState::ExpectSecond
            && field.owner == Owner::Unknown
            && !field.instr.is_empty()
            && !field_is_post_anchor_split_toc(field)
    }

    /// Whether the innermost field may still turn out to be that of a generated list. One that only
    /// begins beside the title does not wait for that.
    fn is_undecided(&self) -> bool {
        (self.open.last()).is_some_and(|field| {
            self.field_is_undecided(field)
                && self.is_heard(field)
                && Some(field.seen_in) > self.title
        })
    }

    /// Whether `field` is nested inside an open generated field active within the current
    /// contents-title and recovery boundary (ignoring older unterminated generated fields from
    /// before the contents title or past the recovery horizon).
    fn has_active_generated_ancestor(&self, field: &ActiveField) -> bool {
        field.around.generated.is_some_and(|index| {
            let ancestor = &self.open[index];
            self.is_heard(ancestor) && Some(ancestor.seen_in) > self.title
        })
    }

    /// Whether a field of the writer's is open that begins after the title of the last list. The list
    /// under that title does not start in there.
    fn in_writers_since_title(&self) -> bool {
        (self.around().writers).is_some_and(|index| Some(self.open[index].began_in) > self.title)
    }

    /// Whether markup that comes next, outside what Quire generated, may be around a part of a field
    /// of Quire's.
    fn may_be_around_generated(&self) -> bool {
        self.paragraph == ParagraphKind::ContentsEntry
            && match self.open.last() {
                Some(field) if field.owner != Owner::Writer => true,
                // No list starts in the instruction of a field.
                Some(field) if field.result.is_none() => false,
                _ => self.follows_title,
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
        note(&mut self.held.next);
        if !self.may_be_around_generated() {
            self.held.count(stats);
        }
    }

    /// Counts what a tracked change took out. That was the writer's, except in a field that may be
    /// that of a generated list.
    pub(super) fn report_deletion(&mut self, stats: &mut DocxStats) {
        self.report(stats, |markup| markup.deletions += 1);
        if self.paragraph != ParagraphKind::ContentsEntry || !self.is_undecided() {
            self.meet_writer(stats);
        } else {
            self.held.pass();
        }
    }

    /// Notes that something comes next that shows nothing itself: spaces, or a part of a field of the
    /// writer's. The markup before it is the writer's too, unless Quire generated it or a field that
    /// nothing has named yet will tell.
    fn meet_writers_markup(&mut self, stats: &mut DocxStats) {
        if self.in_generated() {
            return;
        }
        if self.is_undecided() {
            self.held.pass();
        } else {
            self.held.count(stats);
        }
    }

    /// Notes that something other than markup comes next. It is the writer's, unless Quire generated
    /// it. What Quire left open in the paragraphs before it has lost its end, which must not be taken
    /// for the end that comes next.
    fn meet_writer(&mut self, stats: &mut DocxStats) {
        if self.in_generated() {
            return;
        }
        self.holds_writers |= self.paragraph == ParagraphKind::Manuscript;
        if !std::mem::replace(&mut self.has_closed_broken, true) {
            let number = self.number;
            self.close_generated(|field| field.seen_in < number);
        }
        self.held.count(stats);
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
        } else if self.paragraph == ParagraphKind::ContentsEntry
            && self.follows_title
            && !self.in_writers_since_title()
        {
            Owner::Unknown
        } else {
            self.meet_writers_field(stats);
            Owner::Writer
        };
        let field_id = self.next_field_id;
        self.next_field_id += 1;
        self.open.push(ActiveField {
            owner,
            instr: String::new(),
            instr_truncated: false,
            result: None,
            began_in: self.number,
            field_id,
            seen_in: self.number,
            retired_generated: Retired::default(),
            around: self.around(),
        });
        self.take_retired();
    }

    fn separate(&mut self, stats: &mut DocxStats) {
        self.pass_over_broken(Part::Separator);
        if self.is_of_retired(Part::Separator) {
            return;
        }
        if let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) {
            let kind = classify_field_instr(&top.instr);
            top.result = Some(kind);
            top.seen_in = self.number;
            if self.settle_owner(stats, true) == Owner::Writer {
                count_field(kind, stats);
            }
        }
    }

    fn end(&mut self, stats: &mut DocxStats) {
        self.pass_over_broken(Part::End);
        if self.is_of_retired(Part::End) {
            return;
        }
        let owner = self.settle_owner(stats, true);
        if let Some(ended) = self.close_innermost() {
            if matches!(self.split_toc, SplitTocState::First(id) if id == ended.field_id) {
                if field_is_pre_anchor_split_toc(&ended) {
                    self.split_toc = SplitTocState::ExpectSecond;
                    self.follows_title = true;
                } else {
                    self.split_toc = SplitTocState::None;
                    self.follows_title = false;
                }
            }
            if owner == Owner::Writer && ended.result.is_none() && !ended.instr.is_empty() {
                count_field(classify_field_instr(&ended.instr), stats);
            }
        }
    }

    /// Reads the text of a `w:instrText`.
    pub(super) fn read_instr(&mut self, text: &str, stats: &mut DocxStats) {
        self.pass_over_broken(Part::Instruction);
        if self.is_of_retired(Part::Instruction) {
            return;
        }
        let Some(top) = self.open.last_mut().filter(|top| top.result.is_none()) else {
            return;
        };
        if push_instr(&mut top.instr, text) {
            top.instr_truncated = true;
        }
        top.seen_in = self.number;
        let owner = top.owner;
        let undecided = self.open.last().is_some_and(|f| self.field_is_undecided(f));
        if !undecided {
            self.settle_owner(stats, false);
        } else {
            if owner == Owner::Unknown && self.in_generated_paragraph() {
                // No field of the writer's has a piece of its name in here, wherever it goes on.
                self.give_to_quire(false);
            } else if owner == Owner::Quire {
                // The piece of the name is Quire's whatever it goes on to be, with what is around it.
                self.held.next = Markup::default();
            }
            self.held.give_to_field(self.number);
        }
    }

    /// Closes the innermost fields of Quire's that show here that they lost their end, before this next
    /// part of a field is taken for theirs.
    ///
    /// In the manuscript, a part that the field of the writer's around them can have is that field's,
    /// since without its end it would stay open over the rest of the text. The same goes for a line of
    /// contents, except that an end there is Quire's, and so is more of an instruction that does not
    /// tell yet what the field is. Anywhere else, a field with a result shows that it lost its end when
    /// a part comes that belongs before one, and a field around it lacks that part.
    ///
    /// Once a field is closed, the one around it takes its own separator as if the other had not been in
    /// it. An end in the manuscript goes to the writer's field all the same.
    fn pass_over_broken(&mut self, part: Part) {
        if self.is_for_innermost(part) {
            return;
        }
        while let Some(top) = self.open.last()
            && top.owner != Owner::Writer
            && top.seen_in < self.number
        {
            let can_have_it = part == Part::End || top.result.is_none();
            let may_be_writers = match self.paragraph {
                ParagraphKind::Manuscript => true,
                ParagraphKind::Generated { .. } => false,
                ParagraphKind::ContentsEntry => match part {
                    Part::Instruction => !self.field_is_undecided(top),
                    Part::Separator => true,
                    Part::End => false,
                },
            };
            let is_writers = may_be_writers && self.writers_around_can_have(part);
            if !is_writers && (can_have_it || !top.around.takes_instr) {
                break;
            }
            self.retire_innermost();
            if part == Part::Separator && self.is_for_innermost(part) {
                break;
            }
        }
    }

    /// Whether the innermost field shows that it can have this next part and did not lose its end.
    ///
    /// The name before a separator is whole. A field that it makes the writer's takes that separator.
    ///
    /// A contents list that goes on keeps every part, but in the manuscript none that belongs before
    /// the result of the writer's field: no list starts in an instruction.
    fn is_for_innermost(&self, part: Part) -> bool {
        if part == Part::Separator
            && self
                .open
                .last()
                .is_some_and(|f| self.field_has_writers_name(f))
        {
            return true;
        }
        let writers_lacks_it = self.paragraph == ParagraphKind::Manuscript
            && part != Part::End
            && self.writers_around_can_have(part);
        !writers_lacks_it && (self.in_list() || self.names_list_before(part))
    }

    /// Whether the innermost field of the writer's around the last one can have this next part.
    ///
    /// Around a field of Quire's, one that may be the writer's counts too, if the part would tell: an
    /// instruction does, and a separator does after a name. An end tells nothing.
    fn writers_around_can_have(&self, part: Part) -> bool {
        let Some(top) = self.open.last() else {
            return false;
        };
        let unknown = top.around.unknown.filter(|&index| {
            top.owner == Owner::Quire
                && match part {
                    Part::Instruction => true,
                    Part::Separator => self.field_has_writers_name(&self.open[index]),
                    Part::End => false,
                }
        });
        (unknown.max(top.around.writers))
            .is_some_and(|index| part == Part::End || self.open[index].result.is_none())
    }

    /// Whether this next part is left of a field of Quire's that was closed without its end. Only a
    /// generated paragraph tells that.
    ///
    /// A field that nothing has named yet can have what the closed ones cannot. One of Quire's that is
    /// open takes its own parts first, and so does one that this part makes a contents list. If it waited
    /// for more, it would take in what the writer has next.
    fn is_of_retired(&mut self, part: Part) -> bool {
        if !self.in_generated_paragraph() || self.names_list_before(part) {
            return false;
        }
        let Some(top) = self.open.last_mut() else {
            return false;
        };
        let retired = &mut top.retired_generated;
        let is_left = match (top.owner, part) {
            (Owner::Writer, _) | (Owner::Unknown, Part::End) => retired.ends > 0,
            (Owner::Unknown, _) => retired.separators > 0,
            (Owner::Quire, _) => false,
        };
        if is_left {
            retired.pass(part);
        }
        is_left
    }

    /// Whether the innermost field is a generated contents list by the time that `part` comes. More
    /// letters can follow a name in an instruction, but none after its separator or its end.
    fn names_list_before(&self, part: Part) -> bool {
        part != Part::Instruction
            && (self.open.last()).is_some_and(|field| {
                field.owner != Owner::Writer
                    && names_contents(&field.instr)
                    && self.is_heard(field)
                    && (self.split_toc != SplitTocState::ExpectSecond
                        || field.owner == Owner::Quire
                        || field_is_post_anchor_split_toc(field))
            })
    }

    /// Settles who put the innermost field in the file, now that its instruction tells, and returns
    /// that. What Quire generated has fields of other kinds too. `instr_final` is true at
    /// `separate` and `end`, when no more `w:instrText` can arrive for `top`.
    fn settle_owner(&mut self, stats: &mut DocxStats, instr_final: bool) -> Owner {
        let in_generated_paragraph = self.in_generated_paragraph();
        let expecting_companion = self.split_toc == SplitTocState::ExpectSecond;
        let Some(top) = self.open.last_mut() else {
            return Owner::Writer;
        };
        if top.owner == Owner::Writer {
            self.meet_writers_markup(stats);
            return Owner::Writer;
        }
        let is_list = names_contents(&top.instr);
        let qualifies_as_list = if expecting_companion && top.owner == Owner::Unknown {
            is_list && field_is_post_anchor_split_toc(top)
        } else {
            is_list
        };
        if top.owner == Owner::Unknown && !qualifies_as_list && !in_generated_paragraph {
            top.owner = Owner::Writer;
            if expecting_companion {
                self.split_toc = SplitTocState::None;
                self.follows_title = false;
            }
            self.meet_writers_field(stats);
            self.take_retired();
            return Owner::Writer;
        }
        self.holds_generated_field = true;
        if is_list {
            let field_id = top.field_id;
            let is_split_first = field_is_pre_anchor_split_toc(top);
            let nested_in_active_generated = self
                .open
                .last()
                .is_some_and(|f| self.has_active_generated_ancestor(f));
            if instr_final {
                match self.split_toc {
                    SplitTocState::Ready if is_split_first && !nested_in_active_generated => {
                        self.split_toc = SplitTocState::First(field_id);
                        self.follows_title = true;
                    }
                    SplitTocState::First(id) if id == field_id && is_split_first => {
                        self.follows_title = true;
                    }
                    SplitTocState::ExpectSecond => {
                        self.follows_title = false;
                        self.split_toc = SplitTocState::None;
                    }
                    _ => {
                        self.follows_title = false;
                        self.split_toc = SplitTocState::None;
                    }
                }
            } else if !matches!(self.split_toc, SplitTocState::Ready) {
                self.follows_title = false;
            }
        }
        self.give_to_quire(is_list);
        Owner::Quire
    }

    /// Makes the innermost field one of Quire's.
    fn give_to_quire(&mut self, is_list: bool) {
        let Some(top) = self.open.last_mut() else {
            return;
        };
        top.owner = Owner::Quire;
        // The markup came around a part of this field, unless it belongs to a field before this one.
        let held = std::mem::take(&mut self.held);
        if !is_list && held.field_from < top.began_in {
            self.held.of_field = held.of_field;
            self.held.field_from = held.field_from;
        }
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
        self.has_closed_broken = false;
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
                self.title = Some(number);
            }
            if ends_section {
                self.stop_list();
            }
            if !self.is_undecided() {
                self.held.count(stats);
            } else if (self.open.last()).is_some_and(|field| field.seen_in == number) {
                self.held.give_to_field(number);
            } else {
                // A part that comes later stands beside nothing of this paragraph.
                self.held.count_beside(stats);
            }
        }
        if ends_section || is_of_the_book {
            self.follows_title = false;
            self.split_toc = SplitTocState::None;
        } else if is_contents_title {
            self.follows_title = true;
            self.split_toc = SplitTocState::Ready;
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
        self.follows_title = false;
        self.split_toc = SplitTocState::None;
        self.held.count(stats);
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
        self.follows_title = false;
        self.split_toc = SplitTocState::None;
        self.held.count(stats);
    }

    /// Closes the fields that lost their end, wherever they are among the open ones. Those of the
    /// writer's stay.
    fn close_generated(&mut self, has_lost_its_end: impl Fn(&ActiveField) -> bool) {
        let mut kept = Vec::new();
        while self.around().generated.is_some()
            && let Some(field) = self.open.last()
        {
            if field.owner != Owner::Writer && has_lost_its_end(field) {
                self.retire_innermost();
            } else {
                kept.extend(self.open.pop());
            }
        }
        while let Some(mut field) = kept.pop() {
            field.around = self.around();
            self.open.push(field);
            self.take_retired();
        }
    }

    /// Closes the innermost field, one of Quire's that lost its end.
    fn retire_innermost(&mut self) {
        if let Some(field) = self.open.last_mut() {
            field.retired_generated.add(Retired {
                ends: 1,
                separators: usize::from(field.result.is_none()),
            });
            self.close_innermost();
        }
    }

    /// Closes the innermost field. What can still come of those in it can come in the one around it.
    fn close_innermost(&mut self) -> Option<ActiveField> {
        let field = self.open.pop()?;
        if let Some(around) = self.open.last_mut() {
            (around.retired_generated).add(field.retired_generated);
        }
        Some(field)
    }

    /// Gives the innermost field, if it is the writer's, what can still come in the one around it. That
    /// one has nothing more until this field ends, so what comes until then belongs to neither.
    fn take_retired(&mut self) {
        if let [.., around, top] = self.open.as_mut_slice()
            && top.owner == Owner::Writer
        {
            (top.retired_generated).add(std::mem::take(&mut around.retired_generated));
        }
    }
}
