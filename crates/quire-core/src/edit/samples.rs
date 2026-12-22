//! What a report shows of the titles and blocks an edit changes: which ones its window takes, and
//! the changes of each with a little of the text around them. The report has one budget, the counts
//! of its chapters included, and every part is measured before it is built.

use std::ops::Range;

use super::replace::{
    DiffMark, DiffRun, DiffSegment, MAX_SAMPLE_LIMIT, SampleLocationKind, SampleWindow,
    TypographyDiffSample,
};
use super::smarten::SmartRule;
use crate::archive::json_bytes;
use crate::model::{LiteraryNode, NodeId};
use crate::policy::{
    MAX_COUNTED_TITLE_BYTES, MAX_IMPORT_NODES, MAX_PREVIEW_BYTES, MAX_PREVIEW_CHANGES,
};

/// Characters of unchanged text kept on each side of a change in a sample.
const SAMPLE_CONTEXT_CHARS: usize = 48;

/// Unchanged text up to this length stays whole before the first change and after the last one.
const WHOLE_EDGE_CHARS: usize = SAMPLE_CONTEXT_CHARS * 3 / 2;

/// Unchanged text up to this length stays whole between two changes.
const WHOLE_GAP_CHARS: usize = SAMPLE_CONTEXT_CHARS * 3;

/// Characters listed of a change that is too large to list whole, a few lines of a review.
const CLIPPED_CHANGE_CHARS: usize = 250;

/// JSON bytes a sample takes besides its changes and the text before each: its other fields and
/// the text after the last change, at most 72 characters written three times.
const SAMPLE_SHELL_BYTES: usize = 2 * 1024;

/// JSON bytes a report takes besides its samples and the counts of its chapters: its totals, and
/// for Smart Typography the first substitution of every rule.
const REPORT_SHELL_BYTES: usize = 2 * 1024;

/// JSON bytes a chapter takes in a report besides its title: its counts, and its number in the list
/// of the chapters that change.
const NODE_COUNT_BYTES: usize = 160;

/// Room a report always has for its samples: one clipped change, even with a mark and a run for each
/// character, 256 quotes deep.
const LEAST_SAMPLE_BYTES: usize = 1024 * 1024;

const _: () = assert!(
    MAX_IMPORT_NODES * (NODE_COUNT_BYTES + MAX_COUNTED_TITLE_BYTES)
        + REPORT_SHELL_BYTES
        + LEAST_SAMPLE_BYTES
        <= MAX_PREVIEW_BYTES,
    "the counts of the largest book leave its report no room for a sample"
);

/// JSON bytes of `text` between its quotes, escapes included.
fn text_bytes(text: &str) -> usize {
    json_bytes(text) as usize - 2
}

/// The title of a chapter as a report repeats it beside its counts.
pub(super) fn counted_title(title: &str) -> String {
    if text_bytes(title) <= MAX_COUNTED_TITLE_BYTES {
        return title.to_string();
    }
    let mut left = MAX_COUNTED_TITLE_BYTES - '…'.len_utf8();
    let mut end = 0;
    for ch in title.chars() {
        match left.checked_sub(text_bytes(ch.encode_utf8(&mut [0; 4]))) {
            Some(after) => left = after,
            None => break,
        }
        end += ch.len_utf8();
    }
    format!("{}…", title[..end].trim_end())
}

/// The most JSON bytes a report takes to count the changes in every one of `nodes`.
fn counts_bytes(nodes: &[LiteraryNode]) -> usize {
    (nodes.iter())
        .map(|node| {
            let title = text_bytes(&node.title).min(MAX_COUNTED_TITLE_BYTES);
            NODE_COUNT_BYTES + title + counts_bytes(&node.children)
        })
        .sum()
}

/// What a report may still list.
#[derive(Clone, Copy)]
struct Room {
    changes: usize,
    bytes: usize,
}

/// Picks which changed items become samples, counting every changed item it is offered.
pub(super) struct SampleCursor {
    window: SampleWindow,
    /// Changed items seen so far that pass the node/block-range filter.
    pub(super) seen: usize,
    room: Room,
    /// An item did not fit, so the page ends there.
    full: bool,
}

impl SampleCursor {
    /// `nodes` are the ones whose counts the report holds beside its samples.
    pub(super) fn new(window: SampleWindow, nodes: &[LiteraryNode]) -> Self {
        let counts = REPORT_SHELL_BYTES + counts_bytes(nodes);
        Self {
            window: SampleWindow {
                limit: window.limit.min(MAX_SAMPLE_LIMIT),
                ..window
            },
            seen: 0,
            room: Room {
                changes: MAX_PREVIEW_CHANGES,
                bytes: (MAX_PREVIEW_BYTES.saturating_sub(counts)).max(LEAST_SAMPLE_BYTES),
            },
            full: false,
        }
    }

    fn matches_filter(&self, node_id: NodeId, block_index: Option<usize>) -> bool {
        if !self.window.node_id.is_none_or(|n| n == node_id) {
            return false;
        }
        if self.window.block_start.is_some() || self.window.block_end.is_some() {
            let Some(bi) = block_index else {
                return false;
            };
            if self.window.block_start.is_some_and(|s| bi < s) {
                return false;
            }
            if self.window.block_end.is_some_and(|e| bi >= e) {
                return false;
            }
        }
        true
    }

    /// An empty sample text for `(node_id, block_index)`, when the next changed item is one the
    /// page still takes.
    pub(super) fn open(&self, node_id: NodeId, block_index: Option<usize>) -> Option<SampleText> {
        let wanted = !self.full
            && self.matches_filter(node_id, block_index)
            && self.seen >= self.window.offset
            && self.seen < self.window.offset.saturating_add(self.window.limit);
        let starts_page = self.seen == self.window.offset;
        wanted.then(|| SampleText {
            segments: Vec::new(),
            unchanged: Unchanged::default(),
            room: Room {
                bytes: self.room.bytes.saturating_sub(SAMPLE_SHELL_BYTES),
                ..self.room
            },
            pass_over: if starts_page {
                self.window.occurrence_offset
            } else {
                0
            },
            passed_over: 0,
            starts_page,
            full: false,
            caption_trim: None,
        })
    }

    /// Counts one changed item of `(node_id, block_index)`.
    pub(super) fn count(&mut self, node_id: NodeId, block_index: Option<usize>) {
        if self.matches_filter(node_id, block_index) {
            self.seen += 1;
        }
    }

    /// Adds a sample to the page. An item that did not fit whole waits for the next page, unless
    /// this one starts with it: it then lists as many changes of that item as fit and nothing else.
    pub(super) fn add(
        &mut self,
        samples: &mut Vec<TypographyDiffSample>,
        sample: TypographyDiffSample,
    ) {
        let listed = (sample.segments.iter())
            .filter(|s| s.ordinal.is_some())
            .count();
        self.full = sample.occurrence_offset + listed < sample.count;
        if self.full && !samples.is_empty() {
            return;
        }
        self.room.changes -= listed;
        self.room.bytes = (self.room.bytes).saturating_sub(json_bytes(&sample) as usize + 1);
        samples.push(sample);
    }
}

/// A change, or a match of a search, as its sample lists it. Its parts are read once to measure them
/// and once more to build them.
pub(super) struct ListedChange<'c, After, Runs, Marks> {
    pub text: &'c str,
    /// The stretches of text it leaves, or `None` for a match of a search.
    pub after: Option<After>,
    pub runs: Runs,
    /// Each with the UTF-16 units of `text` before it.
    pub marks: Marks,
    pub rule: Option<SmartRule>,
    pub ordinal: usize,
    /// Where `text` stands in the plain text of its item, in UTF-16 units.
    pub plain: Range<usize>,
}

impl<'c, After, Runs, Marks> ListedChange<'c, After, Runs, Marks>
where
    After: Iterator<Item = &'c str> + Clone,
    Runs: Iterator<Item = DiffRun> + Clone,
    Marks: Iterator<Item = (usize, DiffMark)> + Clone,
{
    /// The segment without its texts, runs and marks.
    fn shell(&self) -> DiffSegment {
        DiffSegment {
            after: self.after.is_some().then(String::new),
            rule: self.rule,
            ordinal: Some(self.ordinal),
            plain_start: Some(self.plain.start),
            plain_end: Some(self.plain.end),
            ..same_segment(String::new())
        }
    }

    /// The JSON bytes this adds to its sample, whose `before` and `after` repeat the texts. `None`
    /// as soon as they pass `room`.
    fn bytes_within(&self, room: usize) -> Option<usize> {
        const LISTS: usize = ",\"runs\":[],\"marks\":[],".len();
        let mut left = room;
        let mut take = |bytes: usize| {
            left = left.checked_sub(bytes)?;
            Some(())
        };
        take(json_bytes(&self.shell()) as usize + LISTS)?;
        take(text_bytes(self.text) * if self.after.is_some() { 2 } else { 3 })?;
        for text in self.after.clone().into_iter().flatten() {
            take(text_bytes(text) * 2)?;
        }
        for run in self.runs.clone() {
            take(json_bytes(&run) as usize + 1)?;
        }
        for (_, mark) in self.marks.clone() {
            take(json_bytes(&mark) as usize + 1)?;
        }
        Some(room - left)
    }

    fn whole(self) -> DiffSegment {
        DiffSegment {
            text: self.text.to_string(),
            after: self.after.clone().map(Iterator::collect),
            runs: self.runs.clone().collect(),
            marks: self.marks.clone().map(|(_, mark)| mark).collect(),
            ..self.shell()
        }
    }

    /// The first characters of a change that is too large to list, on every side of it.
    fn clipped(self) -> DiffSegment {
        let text = first_chars(self.text, CLIPPED_CHANGE_CHARS);
        let units = text.encode_utf16().count();
        let after = self.after.clone().map(|texts| {
            let mut left = CLIPPED_CHANGE_CHARS;
            let mut after = String::new();
            for text in texts {
                let text = first_chars(text, left);
                left -= text.chars().count();
                after.push_str(text);
                if left == 0 {
                    break;
                }
            }
            after
        });
        let mut runs = Vec::new();
        let mut left = CLIPPED_CHANGE_CHARS;
        for run in self.runs.clone() {
            let text = first_chars(&run.text, left).to_string();
            left -= text.chars().count();
            runs.push(DiffRun { text, ..run });
            if left == 0 {
                break;
            }
        }
        let marks = (self.marks.clone())
            .take_while(|(before, _)| *before < units)
            .map(|(before, mark)| DiffMark {
                end: mark.end.min(mark.start + units - before),
                ..mark
            })
            .collect();
        DiffSegment {
            text: text.to_string(),
            after,
            runs,
            marks,
            clipped: true,
            ..self.shell()
        }
    }
}

fn first_chars(text: &str, chars: usize) -> &str {
    let end = text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

/// The text of one sample, taken in as the item is read: every change with the text around it cut
/// to about [`SAMPLE_CONTEXT_CHARS`] characters on word boundaries, as far as the report has room.
pub(super) struct SampleText {
    /// What the sample lists so far, always up to a change.
    segments: Vec<DiffSegment>,
    /// The text since the last change.
    unchanged: Unchanged,
    room: Room,
    /// Changes to leave out before the first one listed, and how many of them were read.
    pass_over: usize,
    passed_over: usize,
    /// The page starts with this item, which then lists a change even if it does not fit whole.
    starts_page: bool,
    /// A change did not fit whole. Nothing after it is listed.
    full: bool,
    caption_trim: Option<CaptionTrim>,
}

impl SampleText {
    /// Whether nothing more is listed, so the rest of the item need not be read.
    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    /// Adds text that stays as it is.
    pub(super) fn same(&mut self, text: &str) {
        if !self.full {
            self.unchanged.push(text);
        }
    }

    /// Adds a change as far as the report has room for it.
    pub(super) fn change<'c>(
        &mut self,
        mut change: ListedChange<
            'c,
            impl Iterator<Item = &'c str> + Clone,
            impl Iterator<Item = DiffRun> + Clone,
            impl Iterator<Item = (usize, DiffMark)> + Clone,
        >,
    ) {
        if self.full {
            return;
        }
        if self.passed_over < self.pass_over {
            self.passed_over += 1;
            self.unchanged.push(change.text);
            return;
        }
        if let Some(trim) = &self.caption_trim {
            change.plain = trim.align(change.plain);
        }
        let is_first = self.segments.is_empty();
        let before = self.unchanged.before_change(is_first);
        let around = before.as_ref().map_or(0, |before| {
            json_bytes(before) as usize + 1 + 2 * text_bytes(&before.text)
        });
        let whole = (self.room.bytes.checked_sub(around))
            .filter(|_| self.room.changes > 0)
            .and_then(|room| change.bytes_within(room));
        let listed = match whole {
            Some(bytes) => {
                self.room.changes -= 1;
                self.room.bytes -= around + bytes;
                change.whole()
            }
            None => {
                self.full = true;
                if !(self.starts_page && is_first) {
                    return;
                }
                change.clipped()
            }
        };
        self.unchanged = Unchanged::default();
        self.segments.extend(before);
        self.segments.push(listed);
    }

    /// Counts the changes that follow from the trimmed caption a top-level image shows.
    pub(super) fn trim_caption(&mut self, trim: Option<CaptionTrim>) {
        self.caption_trim = trim;
    }

    pub(super) fn into_sample(
        mut self,
        node_id: NodeId,
        block_index: Option<usize>,
        location_kind: SampleLocationKind,
        count: usize,
        rules: Vec<SmartRule>,
    ) -> TypographyDiffSample {
        self.segments.extend(self.unchanged.after_changes());
        let mut before = String::new();
        let mut after = String::new();
        for s in &self.segments {
            before.push_str(&s.text);
            after.push_str(s.after.as_deref().unwrap_or(&s.text));
        }
        TypographyDiffSample {
            node_id,
            block_index,
            location_kind,
            before,
            after,
            count,
            occurrence_offset: self.passed_over,
            rules,
            segments: self.segments,
        }
    }
}

fn same_segment(text: String) -> DiffSegment {
    DiffSegment {
        text,
        after: None,
        runs: Vec::new(),
        rule: None,
        ordinal: None,
        plain_start: None,
        plain_end: None,
        marks: Vec::new(),
        clipped: false,
    }
}

/// Unchanged text in reading order. A sample shows it whole while it is short and else its two ends,
/// so nothing between those is kept.
#[derive(Default)]
struct Unchanged {
    /// The first [`WHOLE_GAP_CHARS`] characters.
    head: Vec<char>,
    /// The last [`Self::TAIL_CHARS`] characters.
    tail: Vec<char>,
    chars: usize,
}

impl Unchanged {
    /// The last characters a sample shows, and the one before them, which tells whether they start
    /// with a word.
    const TAIL_CHARS: usize = SAMPLE_CONTEXT_CHARS + 1;

    fn push(&mut self, text: &str) {
        self.chars += text.chars().count();
        let missing = WHOLE_GAP_CHARS - self.head.len();
        self.head.extend(text.chars().take(missing));
        let last = (text.char_indices().rev())
            .nth(Self::TAIL_CHARS - 1)
            .map_or(0, |(at, _)| at);
        self.tail.extend(text[last..].chars());
        let extra = self.tail.len().saturating_sub(Self::TAIL_CHARS);
        self.tail.drain(..extra);
    }

    /// What a sample shows of it before a change, the first one or one that follows another.
    fn before_change(&self, starts_sample: bool) -> Option<DiffSegment> {
        let text = if self.chars == 0 {
            return None;
        } else if starts_sample {
            self.last_words()
        } else if self.chars <= WHOLE_GAP_CHARS {
            self.head.iter().collect()
        } else {
            let (first, last) = (self.first_words(), self.last_words());
            let last = last.trim_start_matches('…').trim_start();
            format!("{} {last}", first.trim_end())
        };
        Some(same_segment(text))
    }

    fn after_changes(&self) -> Option<DiffSegment> {
        (self.chars > 0).then(|| same_segment(self.first_words()))
    }

    /// Its last ~[`SAMPLE_CONTEXT_CHARS`] characters from the start of a word, prefixed `…` when cut.
    fn last_words(&self) -> String {
        if self.chars <= WHOLE_EDGE_CHARS {
            return self.head.iter().collect();
        }
        let (before, last) = self.tail.split_first().expect("the end of a long text");
        let cut_word = (last.iter().position(|c| c.is_whitespace()))
            .filter(|_| !before.is_whitespace())
            .map_or(0, |space| space + 1);
        let mut words = String::from("… ");
        words.extend(&last[cut_word..]);
        words
    }

    /// Its first ~[`SAMPLE_CONTEXT_CHARS`] characters to the end of a word, suffixed `…` when cut.
    fn first_words(&self) -> String {
        if self.chars <= WHOLE_EDGE_CHARS {
            return self.head.iter().collect();
        }
        let (first, after) = self.head.split_at(SAMPLE_CONTEXT_CHARS);
        let end = (first.iter().rposition(|c| c.is_whitespace()))
            .filter(|_| !after[0].is_whitespace())
            .unwrap_or(first.len());
        let mut words: String = first[..end].iter().collect();
        words.push_str(" …");
        words
    }
}

/// Top-level image text trims the caption. Its editable leaf and nested
/// blockquote text retain the original padding, including space-only edits.
pub(super) struct CaptionTrim {
    leading: usize,
    start: usize,
    end: usize,
}

impl CaptionTrim {
    pub(super) fn for_text(text: &str, prefix: usize) -> Option<Self> {
        let visible = text.trim();
        if visible.len() == text.len() {
            return None;
        }
        let leading = text[..text.len() - text.trim_start().len()]
            .encode_utf16()
            .count();
        let start = prefix + leading;
        Some(Self {
            leading,
            start,
            end: start + visible.encode_utf16().count(),
        })
    }

    fn align(&self, plain: Range<usize>) -> Range<usize> {
        let aligned = |at: usize| at.clamp(self.start, self.end) - self.leading;
        aligned(plain.start)..aligned(plain.end)
    }
}
