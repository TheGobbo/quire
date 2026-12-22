//! What a report shows of the titles and blocks an edit changes: which ones its window takes, and
//! the changes of each with a little of the text around them, within a budget for the report.

use super::replace::{
    DiffSegment, MAX_SAMPLE_LIMIT, SampleLocationKind, SampleWindow, TypographyDiffSample,
};
use super::smarten::SmartRule;
use crate::archive::json_bytes;
use crate::model::NodeId;
use crate::policy::{MAX_PREVIEW_BYTES, MAX_PREVIEW_CHANGES};

/// Characters of unchanged text kept on each side of a change in a sample.
const SAMPLE_CONTEXT_CHARS: usize = 48;

/// JSON bytes a sample takes besides its changes and the text before each: its other fields and
/// the text after the last change, at most 72 characters written three times.
const SAMPLE_SHELL_BYTES: usize = 2 * 1024;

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
    pub(super) fn new(window: SampleWindow) -> Self {
        Self {
            window: SampleWindow {
                limit: window.limit.min(MAX_SAMPLE_LIMIT),
                ..window
            },
            seen: 0,
            room: Room {
                changes: MAX_PREVIEW_CHANGES,
                bytes: MAX_PREVIEW_BYTES,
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
        wanted.then(|| SampleText::new(self.room))
    }

    /// Counts one changed item of `(node_id, block_index)`.
    pub(super) fn count(&mut self, node_id: NodeId, block_index: Option<usize>) {
        if self.matches_filter(node_id, block_index) {
            self.seen += 1;
        }
    }

    /// Adds a sample to the page. An item that did not fit whole waits for the next page, unless
    /// this one starts with it: it then lists the first changes of that item and nothing else.
    pub(super) fn add(
        &mut self,
        samples: &mut Vec<TypographyDiffSample>,
        sample: TypographyDiffSample,
    ) {
        let listed = (sample.segments.iter())
            .filter(|s| s.ordinal.is_some())
            .count();
        self.full = listed < sample.count;
        if self.full && !samples.is_empty() {
            return;
        }
        self.room.changes -= listed;
        self.room.bytes -= json_bytes(&sample) as usize + 1;
        samples.push(sample);
    }
}

/// The text of one sample, taken in as the item is read: every change with the text around it cut
/// to about [`SAMPLE_CONTEXT_CHARS`] characters on word boundaries, as far as the report has room.
pub(super) struct SampleText {
    segments: Vec<DiffSegment>,
    /// Unchanged text since the last change.
    unchanged: String,
    room: Room,
    /// A change did not fit. Neither it nor what follows is listed.
    full: bool,
    caption_trim: Option<CaptionTrim>,
}

impl SampleText {
    fn new(room: Room) -> Self {
        Self {
            segments: Vec::new(),
            unchanged: String::new(),
            room: Room {
                bytes: room.bytes.saturating_sub(SAMPLE_SHELL_BYTES),
                ..room
            },
            full: false,
            caption_trim: None,
        }
    }

    /// Whether nothing more is listed, so the rest of the item need not be read.
    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    /// Adds text that stays as it is.
    pub(super) fn same(&mut self, text: &str) {
        if !self.full {
            self.unchanged.push_str(text);
        }
    }

    /// Adds a change whose own text takes `text_bytes`. It is built only if it may fit.
    pub(super) fn change(&mut self, text_bytes: usize, build: impl FnOnce() -> DiffSegment) {
        if self.full || self.room.changes == 0 || text_bytes > self.room.bytes {
            self.full = true;
            return;
        }
        let mut change = build();
        if let Some(trim) = &self.caption_trim {
            trim.align(&mut change);
        }
        let before = self.text_before_change();
        let bytes: usize = before.iter().chain([&change]).map(listed_bytes).sum();
        if bytes > self.room.bytes {
            self.full = true;
            return;
        }
        self.room.changes -= 1;
        self.room.bytes -= bytes;
        self.unchanged.clear();
        self.segments.extend(before);
        self.segments.push(change);
    }

    /// Counts the changes that follow from the trimmed caption a top-level image shows.
    pub(super) fn trim_caption(&mut self, trim: Option<CaptionTrim>) {
        self.caption_trim = trim;
    }

    fn text_before_change(&self) -> Option<DiffSegment> {
        if self.unchanged.is_empty() {
            return None;
        }
        let chars: Vec<char> = self.unchanged.chars().collect();
        Some(same_segment(if self.segments.is_empty() {
            tail_on_word(&chars, SAMPLE_CONTEXT_CHARS)
        } else if chars.len() > SAMPLE_CONTEXT_CHARS * 3 {
            let head = head_on_word(&chars, SAMPLE_CONTEXT_CHARS);
            let tail = tail_on_word(&chars, SAMPLE_CONTEXT_CHARS);
            format!(
                "{} {}",
                head.trim_end(),
                tail.trim_start().trim_start_matches('…').trim_start()
            )
        } else {
            self.unchanged.clone()
        }))
    }

    pub(super) fn into_sample(
        mut self,
        node_id: NodeId,
        block_index: Option<usize>,
        location_kind: SampleLocationKind,
        count: usize,
        rules: Vec<SmartRule>,
    ) -> TypographyDiffSample {
        if !self.unchanged.is_empty() {
            let chars: Vec<char> = self.unchanged.chars().collect();
            let after_changes = head_on_word(&chars, SAMPLE_CONTEXT_CHARS);
            self.segments.push(same_segment(after_changes));
        }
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
    }
}

/// JSON bytes a segment adds to its sample, whose `before` and `after` repeat the segment's text.
fn listed_bytes(segment: &DiffSegment) -> usize {
    let after = segment.after.as_ref().unwrap_or(&segment.text);
    (json_bytes(segment) + 1 + json_bytes(&segment.text) + json_bytes(after)) as usize
}

/// The last ~`n` characters of `chars`, starting on a word boundary, prefixed `…` when cut.
fn tail_on_word(chars: &[char], n: usize) -> String {
    if chars.len() <= n + n / 2 {
        return chars.iter().collect();
    }
    let mut start = chars.len() - n;
    if !chars[start - 1].is_whitespace()
        && let Some(ws) = chars[start..].iter().position(|c| c.is_whitespace())
    {
        start += ws + 1;
    }
    let mut s = String::from("… ");
    s.extend(&chars[start.min(chars.len())..]);
    s
}

/// The first ~`n` characters of `chars`, ending on a word boundary, suffixed `…` when cut.
fn head_on_word(chars: &[char], n: usize) -> String {
    if chars.len() <= n + n / 2 {
        return chars.iter().collect();
    }
    let mut end = n;
    if !chars[end].is_whitespace()
        && let Some(ws) = chars[..end].iter().rposition(|c| c.is_whitespace())
    {
        end = ws;
    }
    let mut s: String = chars[..end].iter().collect();
    s.push_str(" …");
    s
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

    fn align(&self, change: &mut DiffSegment) {
        for pos in [&mut change.plain_start, &mut change.plain_end]
            .into_iter()
            .flatten()
        {
            *pos = (*pos).clamp(self.start, self.end) - self.leading;
        }
    }
}
