//! What a search does to one run of inlines: the matches it finds, what each becomes, and the run
//! that leaves. Counting, previewing and applying a replacement all read the same plan, so a
//! review shows exactly what the edit writes. One [`Layout`] measures that plan and builds it.

use std::borrow::Cow;
use std::ops::Range;

use super::finder::{Finder, Hit, NOTE_MARK, Part};
use super::markup::{MAX_MARKUP_BYTES, MarkupParseError, check_markup_size, leaf_markup_bytes};
use super::plain_text_of_inlines;
use super::replace::{DiffMark, DiffRun};
use super::samples::{ListedChange, SampleText};
use super::splice::compute_diff_hunks;
use crate::model::{
    Inline, expand_tabs_from, normalize_inlines, normalize_preformatted, split_newlines,
};

/// The prose of a run, or the text of one note in it. A note reads as [`NOTE_MARK`] in the text
/// around it, so no match takes one in or reaches over it.
struct Scope<'a> {
    text: String,
    chars: Vec<Char>,
    leaves: Vec<Leaf<'a>>,
    /// The scope's own list of inlines, then every emphasis and strong run in it.
    lists: Vec<List>,
    /// Where a note stands in the plain text of the run, its brackets included.
    span: Range<usize>,
}

/// One character of a scope. Offsets count UTF-16 code units, as JavaScript does.
#[derive(Clone, Copy)]
struct Char {
    leaf: u32,
    byte: usize,
    leaf_offset: usize,
    run_offset: usize,
}

/// A text, superscript, subscript, ruby, line break or note.
struct Leaf<'a> {
    inline: &'a Inline,
    list: u32,
    path: Vec<usize>,
    /// The scope of a note's own text.
    note: Option<usize>,
}

struct List {
    /// The list around this one. The scope's own list is around itself.
    parent: u32,
    depth: u32,
    path: Vec<usize>,
    strong: bool,
    style: Style,
}

/// How the text of a list looks, from the lists around it too.
#[derive(Clone, Copy, Default)]
struct Style {
    strong: bool,
    emphasis: bool,
}

impl Style {
    /// Bytes of the tags that this style opens after text of the style `before`. However the lists
    /// are nested or merged, text that starts to be strong or emphasized has a tag there.
    fn opened_bytes(self, before: Self) -> i64 {
        const TAGS: usize = "<b></b>".len();
        let strong = usize::from(self.strong && !before.strong);
        let emphasis = usize::from(self.emphasis && !before.emphasis);
        ((strong + emphasis) * TAGS) as i64
    }
}

/// Where a stretch of a result belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// In a leaf: it has the leaf's formatting and reading, and a line break stays one.
    Leaf(u32),
    /// Plain text in a list.
    List(u32),
    /// A line break that a replacement brings into preformatted text.
    TypedBreak,
}

/// One stretch of what a match becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    place: Place,
    text: String,
}

impl Piece {
    fn new(place: Place, text: &str) -> Self {
        let text = text.to_string();
        Self { place, text }
    }
}

/// A selected match: the characters it takes in and its number among all matches of the block.
struct Match {
    scope: usize,
    hit: Hit,
    chars: Range<usize>,
    ordinal: usize,
}

/// The selected matches of a run, in reading order.
pub(super) struct RunMatches<'a> {
    scopes: Vec<Scope<'a>>,
    matches: Vec<Match>,
}

/// What one match changes.
struct Change {
    ordinal: usize,
    scope: usize,
    /// The characters of the scope that the result takes the place of.
    chars: Range<usize>,
    /// `None` for a match of a search, which changes nothing.
    result: Option<Vec<Piece>>,
}

/// Characters of a scope and what the edit writes in their place.
type Cut<'p> = (&'p Range<usize>, &'p [Piece]);

/// Every change a replacement makes to a run, in reading order, or every match of a search.
pub(super) struct RunPlan<'a> {
    scopes: Vec<Scope<'a>>,
    changes: Vec<Change>,
    preformatted: bool,
    /// Text around changes that goes with them, in order.
    lost: Vec<Lost>,
}

/// A bracket of a note that loses all its text, or a blank edge that such a note leaves in
/// preformatted text.
struct Lost {
    /// Where it stands in the plain text of the run.
    at: Range<usize>,
    /// Its characters in the prose. The bracket of a note has none.
    chars: Range<usize>,
}

/// Fast pre-check so runs without a match skip flattening completely.
fn run_may_match(run: &[Inline], finder: &Finder) -> bool {
    fn holds_note(run: &[Inline]) -> bool {
        run.iter().any(|inline| match inline {
            Inline::Footnote(_) => true,
            Inline::Emphasis(children) | Inline::Strong(children) => holds_note(children),
            _ => false,
        })
    }
    match run {
        [] => false,
        [Inline::Text(s)] => finder.may_match(s),
        // Plain text writes a note out in brackets, and a pattern could match or miss those.
        _ if finder.is_pattern() && holds_note(run) => true,
        _ => finder.may_match(&plain_text_of_inlines(run)),
    }
}

impl<'a> RunMatches<'a> {
    /// Finds the matches of `run`. `select` is asked once for each, in reading order, and gives its
    /// ordinal unless the edit leaves it out.
    pub(super) fn find(
        run: &'a [Inline],
        finder: &Finder,
        select: impl FnMut() -> Option<usize>,
    ) -> Option<Self> {
        if !run_may_match(run, finder) {
            return None;
        }
        let mut reader = Reader::default();
        reader.scope(|reader, scope| reader.list(run, scope, 0));
        Self::select(reader.scopes, finder, select)
    }

    /// [`Self::find`] for a title or caption, whose `text` stands alone and in no list of inlines.
    pub(super) fn find_in_text(
        text: &'a Inline,
        finder: &Finder,
        select: impl FnMut() -> Option<usize>,
    ) -> Option<Self> {
        if !run_may_match(std::slice::from_ref(text), finder) {
            return None;
        }
        let mut reader = Reader::default();
        reader.scope(|reader, scope| reader.inline(text, scope, 0));
        Self::select(reader.scopes, finder, select)
    }

    fn select(
        scopes: Vec<Scope<'a>>,
        finder: &Finder,
        mut select: impl FnMut() -> Option<usize>,
    ) -> Option<Self> {
        let mut matches = Vec::new();
        for (index, scope) in scopes.iter().enumerate() {
            let notes = scope.leading_notes();
            for hit in finder.find(scope.searched()) {
                let chars = notes + hit.start..notes + hit.end;
                if !scope.text_of(chars.clone()).contains(NOTE_MARK) {
                    matches.push(Match {
                        scope: index,
                        hit,
                        chars,
                        ordinal: 0,
                    });
                }
            }
        }
        matches.sort_by_key(|m| scopes[m.scope].chars[m.chars.start].run_offset);
        matches.retain_mut(|m| match select() {
            Some(ordinal) => {
                m.ordinal = ordinal;
                true
            }
            None => false,
        });
        (!matches.is_empty()).then_some(Self { scopes, matches })
    }

    /// Ordinal and source bytes within the host prose (scope 0) or one of its notes.
    pub(super) fn locations(&self) -> impl Iterator<Item = (usize, usize, Range<usize>)> {
        self.matches
            .iter()
            .map(|m| (m.ordinal, m.scope, m.hit.byte_start..m.hit.byte_end))
    }

    /// Refuses matches that alone become more markup than a block may hold and than it holds now,
    /// before any of that is built. Runs of the block that are done take `settled` bytes, and
    /// `present` is what the whole block takes before the edit. The edited run takes no less than
    /// this counts, until a preformatted one drops the blank lines at its edges.
    pub(super) fn check_size(
        &self,
        finder: &Finder,
        preformatted: bool,
        settled: i64,
        present: i64,
    ) -> Result<(), MarkupParseError> {
        let limit = present.max(MAX_MARKUP_BYTES as i64);
        let mut room = limit - settled;
        let mut layouts = Layout::of_each(&self.scopes, preformatted);
        for m in &self.matches {
            let layout = &mut layouts[m.scope];
            layout.room = room;
            layout.scope.lay_out(finder, m, layout);
            room = layout.room;
            if room < 0 {
                return check_markup_size(limit - room);
            }
        }
        Ok(())
    }

    /// Works out what each match becomes. Matches that leave the run as it is are no changes, and
    /// `None` when there is no other.
    pub(super) fn plan(self, finder: &Finder, preformatted: bool) -> Option<RunPlan<'a>> {
        let Self { scopes, matches } = self;
        let mut layouts = Layout::of_each(&scopes, preformatted);
        let changes: Vec<Change> = (matches.into_iter())
            .filter_map(|m| {
                let result = match finder.is_search() {
                    true => None,
                    false => Some(layouts[m.scope].build(finder, &m)?),
                };
                Some(Change {
                    ordinal: m.ordinal,
                    scope: m.scope,
                    chars: m.chars,
                    result,
                })
            })
            .collect();
        if changes.is_empty() {
            return None;
        }
        let mut plan = RunPlan {
            scopes,
            changes,
            preformatted,
            lost: Vec::new(),
        };
        if !finder.is_search() {
            let emptied = plan.emptied_notes();
            for scope in (plan.scopes.iter().zip(&emptied)).filter_map(|(s, e)| e.then_some(s)) {
                let Range { start, end } = scope.span;
                let brackets = [start..start + 2, end - 1..end];
                (plan.lost).extend(brackets.map(|at| Lost { at, chars: 0..0 }));
            }
            if preformatted {
                plan.trim_blank_edges(&emptied);
            }
            plan.lost.sort_by_key(|lost| lost.at.start);
            let scopes = &plan.scopes;
            (plan.changes).retain(|change| scopes[change.scope].is_changed_by(change));
            if plan.cancels_out() {
                return None;
            }
        }
        (!plan.changes.is_empty()).then_some(plan)
    }
}

/// Reads a run into its scopes, the prose first and then every note in reading order.
#[derive(Default)]
struct Reader<'a> {
    scopes: Vec<Scope<'a>>,
    path: Vec<usize>,
    run_offset: usize,
}

impl<'a> Reader<'a> {
    /// Opens a scope for what `read` reads into it.
    fn scope(&mut self, read: impl FnOnce(&mut Self, usize)) -> usize {
        let scope = self.scopes.len();
        self.scopes.push(Scope {
            text: String::new(),
            chars: Vec::new(),
            leaves: Vec::new(),
            lists: vec![List {
                parent: 0,
                depth: 0,
                path: self.path.clone(),
                strong: false,
                style: Style::default(),
            }],
            span: 0..0,
        });
        read(self, scope);
        scope
    }

    fn list(&mut self, inlines: &'a [Inline], scope: usize, list: u32) {
        for (index, inline) in inlines.iter().enumerate() {
            self.path.push(index);
            self.inline(inline, scope, list);
            self.path.pop();
        }
    }

    fn inline(&mut self, inline: &'a Inline, scope: usize, list: u32) {
        match inline {
            Inline::Text(text)
            | Inline::Superscript(text)
            | Inline::Subscript(text)
            | Inline::Ruby { base: text, .. } => self.leaf(inline, scope, list, text),
            Inline::LineBreak => self.leaf(inline, scope, list, " "),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                let lists = &mut self.scopes[scope].lists;
                let inner = lists.len() as u32;
                let around = &lists[list as usize];
                let (strong, mut style) = (matches!(inline, Inline::Strong(_)), around.style);
                style.strong |= strong;
                style.emphasis |= !strong;
                lists.push(List {
                    parent: list,
                    depth: around.depth + 1,
                    path: self.path.clone(),
                    strong,
                    style,
                });
                self.list(children, scope, inner);
            }
            Inline::Footnote(children) => {
                // In plain text a note reads ` [its text]`, which is no part of the prose.
                let at = self.run_offset;
                self.leaf(inline, scope, list, NOTE_MARK.encode_utf8(&mut [0; 4]));
                self.run_offset = at + 2;
                let note = self.scope(|reader, note| reader.list(children, note, 0));
                self.run_offset += 1;
                self.scopes[note].span = at..self.run_offset;
                let leaves = &mut self.scopes[scope].leaves;
                leaves.last_mut().expect("the note's leaf").note = Some(note);
            }
        }
    }

    fn leaf(&mut self, inline: &'a Inline, scope: usize, list: u32, text: &str) {
        let scope = &mut self.scopes[scope];
        let leaf = scope.leaves.len() as u32;
        scope.leaves.push(Leaf {
            inline,
            list,
            path: self.path.clone(),
            note: None,
        });
        let mut leaf_offset = 0;
        for ch in text.chars() {
            scope.chars.push(Char {
                leaf,
                byte: scope.text.len(),
                leaf_offset,
                run_offset: self.run_offset,
            });
            scope.text.push(ch);
            leaf_offset += ch.len_utf16();
            self.run_offset += ch.len_utf16();
        }
    }
}

impl<'a> Scope<'a> {
    fn leading_notes(&self) -> usize {
        self.text.len() - self.text.trim_start_matches(NOTE_MARK).len()
    }

    /// The text a search reads, without the notes at either end, so that `^` and `$` hold at the
    /// first and last characters a reader sees. Hits count from its start.
    fn searched(&self) -> &str {
        self.text.trim_matches(NOTE_MARK)
    }

    fn byte_at(&self, char: usize) -> usize {
        self.chars.get(char).map_or(self.text.len(), |c| c.byte)
    }

    fn text_of(&self, chars: Range<usize>) -> &str {
        &self.text[self.byte_at(chars.start)..self.byte_at(chars.end)]
    }

    fn leaf_at(&self, char: usize) -> u32 {
        self.chars[char].leaf
    }

    fn leaf(&self, leaf: u32) -> &Leaf<'a> {
        &self.leaves[leaf as usize]
    }

    /// The characters at `bytes` of the text a search reads.
    fn chars_at(&self, bytes: Range<usize>) -> Range<usize> {
        let notes = self.leading_notes();
        let char = |byte| self.chars.partition_point(|c| c.byte < notes + byte);
        char(bytes.start)..char(bytes.end)
    }

    /// `chars` cut where one leaf ends and the next begins.
    fn by_leaf(&self, chars: Range<usize>) -> impl Iterator<Item = (u32, Range<usize>)> + Clone {
        let mut start = chars.start;
        self.chars[chars]
            .chunk_by(|a, b| a.leaf == b.leaf)
            .map(move |group| {
                let chars = start..start + group.len();
                start = chars.end;
                (group[0].leaf, chars)
            })
    }

    /// The list that holds text at `place`.
    fn list_of(&self, place: Place) -> u32 {
        match place {
            Place::Leaf(leaf) => self.leaf(leaf).list,
            Place::List(list) => list,
            Place::TypedBreak => 0,
        }
    }

    fn is_break(&self, place: Place) -> bool {
        match place {
            Place::Leaf(leaf) => *self.leaf(leaf).inline == Inline::LineBreak,
            Place::List(_) => false,
            Place::TypedBreak => true,
        }
    }

    /// Where text typed over the character `char` goes: into its leaf, or into the list that a line
    /// break stood in.
    fn place_of(&self, char: usize) -> Place {
        let leaf = self.leaf_at(char);
        if self.is_break(Place::Leaf(leaf)) {
            Place::List(self.leaf(leaf).list)
        } else {
            Place::Leaf(leaf)
        }
    }

    /// Where text of a pattern typed over `chars` goes: to the first of them. A ruby whose base is
    /// not all that it replaces ends there, and its reading does not pass to the text.
    fn place_over(&self, chars: Range<usize>) -> Place {
        let first = self.leaf(self.leaf_at(chars.start));
        let in_one_leaf = self.leaf_at(chars.start) == self.leaf_at(chars.end - 1);
        if matches!(first.inline, Inline::Ruby { .. }) && !in_one_leaf {
            Place::List(first.list)
        } else {
            self.place_of(chars.start)
        }
    }

    /// Whether text next to other text of the same place is one stretch with it. A ruby that is put
    /// back `again` is another one, with a reading of its own, and so is every line break.
    fn joins(&self, place: Place, again: bool) -> bool {
        match place {
            Place::List(_) => true,
            Place::TypedBreak => false,
            Place::Leaf(leaf) => match self.leaf(leaf).inline {
                Inline::Text(_) | Inline::Superscript(_) | Inline::Subscript(_) => true,
                Inline::Ruby { .. } => !again,
                _ => false,
            },
        }
    }

    fn common_list(&self, a: u32, b: u32) -> u32 {
        let list = |id: u32| &self.lists[id as usize];
        let (mut a, mut b) = (a, b);
        while a != b {
            if list(a).depth >= list(b).depth {
                a = list(a).parent;
            } else {
                b = list(b).parent;
            }
        }
        a
    }

    /// Where text typed between the characters `before` and `after` goes: into the leaf both are in,
    /// or as plain text into the innermost list around both. The base of a ruby takes in only what
    /// is typed between two of its neighboring characters.
    fn place_between(&self, before: usize, after: usize) -> Place {
        let (a, b) = (self.leaf_at(before), self.leaf_at(after));
        let touching = before + 1 == after;
        if a == b && self.joins(Place::Leaf(a), !touching) {
            return Place::Leaf(a);
        }
        Place::List(self.common_list(self.leaf(a).list, self.leaf(b).list))
    }

    /// Where text typed before or after everything a match puts back goes: into the leaf that holds
    /// all of it, or as plain text into the innermost list around it.
    fn place_around(&self, kept: &[Range<usize>]) -> Place {
        let mut leaves = kept.iter().flat_map(|k| self.by_leaf(k.clone()));
        let (first, _) = leaves.next().expect("text put back");
        let (mut single, mut list) = (true, self.leaf(first).list);
        for (leaf, _) in leaves {
            single &= leaf == first;
            list = self.common_list(list, self.leaf(leaf).list);
        }
        if single && self.joins(Place::Leaf(first), true) {
            Place::Leaf(first)
        } else {
            Place::List(list)
        }
    }

    /// Adds what `m` becomes to `out`: the text its groups caught, as it is formatted there, and the
    /// text typed around it. `false` when that is all of the match and nothing else.
    fn lay_out(&self, finder: &Finder, m: &Match, out: &mut Layout) -> bool {
        let mut kept: Vec<Range<usize>> = Vec::new();
        let mut typed = vec![Cow::Borrowed("")];
        for part in finder.replacement(self.searched(), m.hit) {
            let last = typed.last_mut().expect("one before every kept stretch");
            match part {
                Part::Typed(text) => *last += text,
                Part::Source(bytes) => {
                    let chars = self.chars_at(bytes);
                    match kept.last_mut() {
                        Some(k) if last.is_empty() && k.end == chars.start => k.end = chars.end,
                        _ => {
                            kept.push(chars);
                            typed.push(Cow::Borrowed(""));
                        }
                    }
                }
            }
        }
        if typed.iter().all(|t| t.is_empty()) && matches!(&kept[..], [all] if *all == m.chars) {
            return false;
        }
        out.go_to(m.chars.start);

        // Text caught in the order it is put back leaves gaps, and what is typed between takes
        // the place of a gap. Text that is moved or repeated leaves none where it is used.
        let moved = kept.windows(2).any(|k| k[1].start < k[0].end);
        let mut used = vec![false; if moved { m.chars.len() } else { 0 }];
        for k in kept.iter().filter(|_| moved) {
            used[k.start - m.chars.start..k.end - m.chars.start].fill(true);
        }
        for (index, typed) in typed.iter().enumerate() {
            if out.room < 0 {
                break;
            }
            let before = index.checked_sub(1).map(|i| &kept[i]);
            let after = kept.get(index);
            let gap =
                before.map_or(m.chars.start, |k| k.end)..after.map_or(m.chars.end, |k| k.start);
            let in_use = |gap: &Range<usize>| {
                moved && used[gap.start - m.chars.start..gap.end - m.chars.start].contains(&true)
            };
            if typed.is_empty() {
                // Nothing takes the place of the gap.
            } else if !gap.is_empty() && !in_use(&gap) {
                let around = (before.map(|k| k.end - 1), after.map(|k| k.start));
                self.type_over(out, gap, around, typed, finder.is_pattern());
            } else {
                // The base of a ruby that the match cuts goes on outside the match.
                let place = match (before, after) {
                    (Some(b), Some(a)) => self.place_between(b.end - 1, a.start),
                    (Some(b), None) if self.cuts_ruby(b.end) && b.end == m.chars.end => {
                        self.place_of(b.end)
                    }
                    (None, Some(a)) if self.cuts_ruby(a.start) && a.start == m.chars.start => {
                        self.place_of(a.start)
                    }
                    _ => self.place_around(&kept),
                };
                out.push(place, typed, false);
            }
            if let Some(k) = after {
                out.keep(k.clone(), before.is_some_and(|b| k.start < b.end));
            }
        }
        out.at = m.chars.end;
        true
    }

    /// Whether the characters on both sides of `char` belong to one ruby.
    fn cuts_ruby(&self, char: usize) -> bool {
        (1..self.chars.len()).contains(&char)
            && self.leaf_at(char - 1) == self.leaf_at(char)
            && matches!(self.leaf(self.leaf_at(char)).inline, Inline::Ruby { .. })
    }

    /// Types `typed` over the characters of `gap`. Literal text takes the place of the first of
    /// them. Text of a pattern moves only what differs, so what it types back stays as it is
    /// formatted, line breaks included. `around` holds the kept characters on either side.
    fn type_over(
        &self,
        out: &mut Layout,
        gap: Range<usize>,
        around: (Option<usize>, Option<usize>),
        typed: &str,
        is_pattern: bool,
    ) {
        let place = self.place_of(gap.start);
        let one_leaf =
            |char: Option<usize>| char.is_none_or(|c| self.leaf_at(c) == self.leaf_at(gap.start));
        let in_one_leaf = one_leaf(Some(gap.end - 1)) && one_leaf(around.0) && one_leaf(around.1);
        if !is_pattern || in_one_leaf && matches!(place, Place::Leaf(_)) {
            return out.push(place, typed, false);
        }
        let old: Vec<char> = self.text_of(gap.clone()).chars().collect();
        let new: Vec<char> = typed.chars().collect();
        let mut at = gap.start;
        for hunk in compute_diff_hunks(&old, &new) {
            let (start, end) = (gap.start + hunk.old_start, gap.start + hunk.old_end);
            out.keep(at..start, false);
            let place = match around {
                _ if start < end => self.place_over(start..end),
                (Some(before), _) if start == gap.start => self.place_between(before, start),
                (_, Some(after)) if start == gap.end => self.place_between(start - 1, after),
                _ => {
                    // It joins the character before it, or else the one after it. A line break has
                    // no text to join, and a ruby ends with its base.
                    let before = start.saturating_sub(1).max(gap.start);
                    let after = start.min(gap.end - 1);
                    let joined = [before, after].map(|char| Place::Leaf(self.leaf_at(char)));
                    (joined.into_iter())
                        .find(|place| self.joins(*place, !self.cuts_ruby(start)))
                        .unwrap_or_else(|| self.place_between(before, after))
                }
            };
            out.push(place, &hunk.replacement, false);
            at = end;
        }
        out.keep(at..gap.end, false);
    }

    /// The inlines that `pieces` make on their own. No match takes in a note, so they have none.
    fn write(&self, pieces: &[Piece]) -> Vec<Inline> {
        let no_note = |_| Vec::new();
        let mut writer = Writer::new(self, &no_note);
        writer.pieces(pieces);
        normalize_inlines(writer.finish())
    }

    /// Whether the run reads or looks different once `change` is made alone.
    fn is_changed_by(&self, change: &Change) -> bool {
        let Some(result) = &change.result else {
            return true;
        };
        let text = self.text_of(change.chars.clone());
        let length: usize = result.iter().map(|p| p.text.len()).sum();
        if length != text.len() || !result.iter().flat_map(|p| p.text.chars()).eq(text.chars()) {
            return true;
        }
        // The same text can still differ in its formatting, its readings or its line breaks.
        let kept: Vec<Piece> = (self.by_leaf(change.chars.clone()))
            .map(|(leaf, chars)| Piece::new(Place::Leaf(leaf), self.text_of(chars)))
            .collect();
        if *result == kept {
            return false;
        }
        // A ruby that the change cuts stays whole only when its own text is next to the cut.
        let splits_ruby = |char: usize, piece: Option<&Piece>| {
            self.cuts_ruby(char)
                && piece.map(|piece| piece.place) != Some(Place::Leaf(self.leaf_at(char)))
        };
        splits_ruby(change.chars.start, result.first())
            || splits_ruby(change.chars.end, result.last())
            || self.write(result) != self.write(&kept)
    }
}

/// Takes in what the matches of a scope become, stretch by stretch in reading order, as its block
/// stores it: a newline typed into a preformatted one is a line break there, and a tab fills to its
/// stop. It counts the markup that [`Writer`] makes of the stretches, so a result has a size before
/// it is built.
struct Layout<'s, 'a> {
    scope: &'s Scope<'a>,
    preformatted: bool,
    /// The characters before this one are done.
    at: usize,
    /// The column of its line that the next stretch starts in.
    column: usize,
    /// Where the last stretch is, and the style it has there.
    last: Option<Place>,
    style: Style,
    /// Bytes of markup there is room for. Below zero there is more than fits.
    room: i64,
    /// The stretches of a result that is built, neighbors of one place joined.
    pieces: Option<Vec<Piece>>,
}

impl<'s, 'a> Layout<'s, 'a> {
    fn of_each(scopes: &'s [Scope<'a>], preformatted: bool) -> Vec<Self> {
        let layout = |scope| Self {
            scope,
            preformatted,
            at: 0,
            column: 0,
            last: None,
            style: Style::default(),
            room: i64::MAX,
            pieces: None,
        };
        scopes.iter().map(layout).collect()
    }

    /// The stretches that `m` becomes, or `None` when it stays as it is.
    fn build(&mut self, finder: &Finder, m: &Match) -> Option<Vec<Piece>> {
        self.pieces = Some(Vec::new());
        let changes = self.scope.lay_out(finder, m, self);
        self.pieces.take().filter(|_| changes)
    }

    /// Goes past the text before `char`, which stays as it is. Only tags around strong and emphasized
    /// text count there, since a result can make it open them again. A note may go with its text, so
    /// it counts as if it was not there.
    fn go_to(&mut self, char: usize) {
        let scope = self.scope;
        for (leaf, chars) in scope.by_leaf(self.at..char) {
            let inline = scope.leaf(leaf).inline;
            if matches!(inline, Inline::Footnote(_)) {
                continue;
            }
            self.enter(Place::Leaf(leaf), false);
            match inline {
                Inline::LineBreak => self.column = 0,
                Inline::Text(_) => {
                    expand_tabs_from(scope.text_of(chars), &mut self.column);
                }
                _ => self.column += chars.len(),
            }
        }
        self.at = char;
    }

    /// Puts `chars` back as they are. With `again`, their first leaf was put back before.
    fn keep(&mut self, chars: Range<usize>, again: bool) {
        let mut again = again;
        for (leaf, chars) in self.scope.by_leaf(chars) {
            self.push(Place::Leaf(leaf), self.scope.text_of(chars), again);
            again = false;
        }
    }

    /// Adds `text` at `place` in the lines of its block.
    fn push(&mut self, place: Place, text: &str, again: bool) {
        if !self.preformatted || !self.scope.is_plain(place) {
            if self.scope.is_break(place) {
                self.column = 0;
            } else {
                self.column += text.chars().count();
            }
            return self.add(place, text, again);
        }
        for (index, line) in split_newlines(text).enumerate() {
            if index > 0 {
                self.add(Place::TypedBreak, " ", false);
                self.column = 0;
            }
            let line = expand_tabs_from(line, &mut self.column);
            self.add(place, &line, again);
        }
    }

    fn add(&mut self, place: Place, text: &str, again: bool) {
        if text.is_empty() {
            return;
        }
        let goes_on = self.enter(place, again);
        let leaf = match place {
            _ if goes_on => None,
            Place::Leaf(leaf) => Some(self.scope.leaf(leaf).inline),
            Place::List(_) => None,
            Place::TypedBreak => Some(&Inline::LineBreak),
        };
        self.room -= leaf_markup_bytes(leaf, text);
        let Some(pieces) = &mut self.pieces else {
            return;
        };
        match pieces.last_mut() {
            Some(last) if goes_on => last.text.push_str(text),
            _ => pieces.push(Piece::new(place, text)),
        }
    }

    /// Moves on to `place` and counts the tags of strong and emphasized text that open there. Tells
    /// whether a stretch at `place` is one with the last.
    fn enter(&mut self, place: Place, again: bool) -> bool {
        let style = self.scope.lists[self.scope.list_of(place) as usize].style;
        self.room -= style.opened_bytes(self.style);
        self.style = style;
        self.last.replace(place) == Some(place) && self.scope.joins(place, again)
    }
}

/// Builds the inlines of a scope from stretches of text and their places.
struct Writer<'s, 'a, 'n> {
    scope: &'s Scope<'a>,
    /// Writes the text of the note with this scope.
    /// A note without any is left out.
    note: &'n dyn Fn(usize) -> Vec<Inline>,
    /// The lists open at this point, outermost first, and what they hold.
    open: Vec<(u32, Vec<Inline>)>,
    last: Option<Place>,
}

impl<'s, 'a, 'n> Writer<'s, 'a, 'n> {
    fn new(scope: &'s Scope<'a>, note: &'n dyn Fn(usize) -> Vec<Inline>) -> Self {
        Self {
            scope,
            note,
            open: vec![(0, Vec::new())],
            last: None,
        }
    }

    fn keep(&mut self, chars: Range<usize>) {
        for (leaf, chars) in self.scope.by_leaf(chars) {
            self.push(Place::Leaf(leaf), self.scope.text_of(chars), false);
        }
    }

    /// The first piece goes on with the text before it. Neighbors that could be joined already are,
    /// so another piece of the same ruby is the ruby once more.
    fn pieces(&mut self, pieces: &[Piece]) {
        for (index, piece) in pieces.iter().enumerate() {
            self.push(piece.place, &piece.text, index > 0);
        }
    }

    fn push(&mut self, place: Place, text: &str, again: bool) {
        let leaf = match place {
            Place::Leaf(leaf) => Some(self.scope.leaf(leaf)),
            Place::List(_) | Place::TypedBreak => None,
        };
        if self.last == Some(place)
            && self.scope.joins(place, again)
            && let Some((_, list)) = self.open.last_mut()
            && let Some(
                Inline::Text(last)
                | Inline::Superscript(last)
                | Inline::Subscript(last)
                | Inline::Ruby { base: last, .. },
            ) = list.last_mut()
        {
            last.push_str(text);
            return;
        }
        let note = leaf.and_then(|l| l.note).map(self.note);
        if note.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        self.enter(self.scope.list_of(place));
        let text = || text.to_string();
        let inline = match (place, leaf.map(|l| l.inline)) {
            (Place::TypedBreak, _) | (_, Some(Inline::LineBreak)) => Inline::LineBreak,
            (_, Some(Inline::Superscript(_))) => Inline::Superscript(text()),
            (_, Some(Inline::Subscript(_))) => Inline::Subscript(text()),
            (_, Some(Inline::Ruby { annotation, .. })) => Inline::Ruby {
                base: text(),
                annotation: annotation.clone(),
            },
            (_, Some(Inline::Footnote(_))) => Inline::Footnote(note.unwrap_or_default()),
            _ => Inline::Text(text()),
        };
        let (_, list) = self.open.last_mut().expect("the scope's own list is open");
        list.push(inline);
        self.last = Some(place);
    }

    /// Closes the open lists that `list` is not in and opens those around it that are not open.
    fn enter(&mut self, list: u32) {
        let lists = &self.scope.lists;
        while let Some(&(open, _)) = self.open.last()
            && self.scope.common_list(open, list) != open
        {
            self.close();
        }
        let from = self.open.len();
        let mut inner = list;
        while self.open[from - 1].0 != inner {
            self.open.insert(from, (inner, Vec::new()));
            inner = lists[inner as usize].parent;
        }
    }

    fn close(&mut self) {
        let (list, inlines) = self.open.pop().expect("an open list");
        let (_, around) = self.open.last_mut().expect("the scope's own list is open");
        around.push(if self.scope.lists[list as usize].strong {
            Inline::Strong(inlines)
        } else {
            Inline::Emphasis(inlines)
        });
    }

    fn finish(mut self) -> Vec<Inline> {
        self.enter(0);
        self.open.pop().map_or_else(Vec::new, |(_, run)| run)
    }
}

impl RunPlan<'_> {
    /// How many matches change the run, or how many a search found.
    pub(super) fn len(&self) -> usize {
        self.changes.len()
    }

    /// The run with every change made, in the shape its block stores.
    pub(super) fn result(&self) -> Vec<Inline> {
        let mut cuts: Vec<Vec<Cut>> = vec![Vec::new(); self.scopes.len()];
        for change in &self.changes {
            let result = change.result.as_deref().unwrap_or_default();
            cuts[change.scope].push((&change.chars, result));
        }
        for lost in self.lost.iter().filter(|lost| !lost.chars.is_empty()) {
            cuts[0].push((&lost.chars, &[]));
        }
        cuts[0].sort_by_key(|(chars, _)| chars.start);
        self.in_stored_shape(self.scope_result(0, &cuts))
    }

    /// [`Self::result`] of a title or caption.
    pub(super) fn result_text(&self) -> String {
        plain_text_of_inlines(&self.result())
    }

    fn in_stored_shape(&self, run: Vec<Inline>) -> Vec<Inline> {
        if self.preformatted {
            normalize_preformatted(run)
        } else {
            normalize_inlines(run)
        }
    }

    fn scope_result(&self, scope: usize, cuts: &[Vec<Cut>]) -> Vec<Inline> {
        let write_note = |note| self.scope_result(note, cuts);
        let mut writer = Writer::new(&self.scopes[scope], &write_note);
        let mut at = 0;
        for (chars, result) in &cuts[scope] {
            writer.keep(at..chars.start);
            writer.pieces(result);
            at = chars.end;
        }
        writer.keep(at..self.scopes[scope].chars.len());
        writer.finish()
    }

    /// Whether changes of different lengths leave together the run that was there, as when one drops
    /// a letter that the next one repeats.
    fn cancels_out(&self) -> bool {
        let lengths = |change: &Change| {
            let result: usize = (change.result.iter().flatten()).map(|p| p.text.len()).sum();
            let source = self.scopes[change.scope].text_of(change.chars.clone());
            (source.len(), result)
        };
        let (before, after) =
            (self.changes.iter().map(lengths)).fold((0, 0), |sum, (b, a)| (sum.0 + b, sum.1 + a));
        before == after
            && self.changes.iter().map(lengths).any(|(b, a)| b != a)
            && self.result() == self.in_stored_shape(self.original())
    }

    fn original(&self) -> Vec<Inline> {
        self.scope_result(0, &vec![Vec::new(); self.scopes.len()])
    }

    /// Which notes lose all their text. They go with it.
    fn emptied_notes(&self) -> Vec<bool> {
        let mut left: Vec<usize> = self.scopes.iter().map(|s| s.chars.len()).collect();
        for change in &self.changes {
            if change.result.as_ref().is_some_and(Vec::is_empty) {
                left[change.scope] -= change.chars.len();
            }
        }
        let mut emptied = vec![false; self.scopes.len()];
        // A note stands before the notes inside it.
        for (index, scope) in self.scopes.iter().enumerate().skip(1).rev() {
            let inner = scope.leaves.iter().filter_map(|leaf| leaf.note);
            let emptied_inside = inner.filter(|&note| emptied[note]).count();
            emptied[index] = !scope.chars.is_empty() && left[index] == emptied_inside;
        }
        emptied
    }

    /// Takes the blank lines at either end of the run, which a preformatted block does not store,
    /// out of the results that leave them, and the text around those with them.
    fn trim_blank_edges(&mut self, emptied_notes: &[bool]) {
        /// One character of the changed run and whose it is. A change also has one of its own, so
        /// that one leaving nothing still has its place.
        #[derive(Clone, Copy)]
        enum Origin {
            Source(usize),
            /// A note that goes with its text.
            Emptied,
            Change(usize),
            Result(usize),
        }
        #[derive(Clone, Copy, PartialEq)]
        enum Shown {
            Break,
            Blank,
            Text,
        }
        let scope = &self.scopes[0];
        // A break has its own place, so each remaining stretch belongs to just one line.
        let shown = |place: Place, text: &str| match place {
            _ if scope.is_break(place) => Shown::Break,
            Place::Leaf(leaf) if scope.leaf(leaf).inline.is_blank_on_line(Some(text)) => {
                Shown::Blank
            }
            Place::List(_) if text.trim().is_empty() => Shown::Blank,
            _ => Shown::Text,
        };
        let mut units: Vec<(Origin, Shown)> = Vec::new();
        let source = |chars: Range<usize>, units: &mut Vec<_>| {
            for (leaf, chars) in scope.by_leaf(chars) {
                if scope
                    .leaf(leaf)
                    .note
                    .is_some_and(|note| emptied_notes[note])
                {
                    units.push((Origin::Emptied, Shown::Blank));
                    continue;
                }
                let kind = shown(Place::Leaf(leaf), scope.text_of(chars.clone()));
                units.extend(chars.map(|i| (Origin::Source(i), kind)));
            }
        };
        let mut at = 0;
        for (index, change) in self.changes.iter().enumerate() {
            if change.scope != 0 {
                continue;
            }
            source(at..change.chars.start, &mut units);
            units.push((Origin::Change(index), Shown::Blank));
            for piece in change.result.iter().flatten() {
                let kind = shown(piece.place, &piece.text);
                units.extend(piece.text.chars().map(|_| (Origin::Result(index), kind)));
            }
            at = change.chars.end;
        }
        source(at..scope.chars.len(), &mut units);

        let is = |kind: Shown| move |unit: &(Origin, Shown)| unit.1 == kind;
        let (text, line_break) = (is(Shown::Text), is(Shown::Break));
        let (head, tail) = match units.iter().position(text) {
            Some(first) => {
                let last = units.iter().rposition(text).unwrap_or(first);
                let head = units[..first].iter().rposition(line_break);
                let tail = units[last..].iter().position(line_break);
                (
                    head.map_or(0, |i| i + 1),
                    tail.map_or(units.len(), |i| last + i),
                )
            }
            None => (units.len(), units.len()),
        };
        for (edge, at_start) in [(&units[..head], true), (&units[tail..], false)] {
            // Text before the first change of an edge goes with it, and text after a change with
            // that one. No change reaches over a note.
            let mut untaken: Option<Range<usize>> = None;
            let mut taker = None;
            let mut lost = Vec::new();
            let mut dropped: Vec<(usize, usize)> = Vec::new();
            for &(origin, _) in edge {
                match origin {
                    Origin::Source(char) => match taker {
                        Some(index) => {
                            let change: &mut Change = &mut self.changes[index];
                            change.chars.end = change.chars.end.max(char + 1);
                        }
                        None => untaken.get_or_insert(char..char).end = char + 1,
                    },
                    Origin::Emptied => {
                        lost.extend(untaken.take());
                        taker = None;
                    }
                    Origin::Change(index) => {
                        if let Some(before) = untaken.take() {
                            self.changes[index].chars.start = before.start;
                        }
                        taker = Some(index);
                    }
                    Origin::Result(index) => {
                        taker = Some(index);
                        match dropped.last_mut() {
                            Some((last, chars)) if *last == index => *chars += 1,
                            _ => dropped.push((index, 1)),
                        }
                    }
                }
            }
            for (index, chars) in dropped {
                if let Some(result) = &mut self.changes[index].result {
                    drop_chars(result, chars, at_start);
                }
            }
            lost.extend(untaken);
            let scope = &self.scopes[0];
            self.lost.extend(lost.into_iter().map(|chars| Lost {
                at: scope.run_offsets(chars.clone()),
                chars,
            }));
        }
    }

    /// Adds the run, which reads as `text`, to `sample`. Its block reaches the run `offset` UTF-16
    /// units into its own text and by `path`.
    pub(super) fn show(&self, text: &str, offset: usize, path: &[usize], sample: &mut SampleText) {
        let (mut rest, mut at) = (text, 0);
        let mut take = |to: usize| {
            let mut bytes = 0;
            for ch in rest.chars() {
                if at >= to {
                    break;
                }
                at += ch.len_utf16();
                bytes += ch.len_utf8();
            }
            let (taken, left) = rest.split_at(bytes);
            rest = left;
            taken
        };
        let mut lost = self.lost.iter().peekable();
        for change in &self.changes {
            if sample.is_full() {
                return;
            }
            let scope = &self.scopes[change.scope];
            let Range { mut start, mut end } = scope.run_offsets(change.chars.clone());
            // A note that goes is next to the changes that empty it, and a blank edge next to that.
            let (mut before, mut after) = (Vec::new(), Vec::new());
            while let Some(lost) = lost.next_if(|lost| lost.at.start < start) {
                before.push(lost);
            }
            start = before.first().map_or(start, |lost| lost.at.start);
            while let Some(lost) = lost.next_if(|lost| lost.at.start == end) {
                end = lost.at.end;
                after.push(lost);
            }
            let marks_of = |lost: &Lost| self.scopes[0].marks(lost.chars.clone(), start, path);
            sample.same(take(start));
            sample.change(ListedChange {
                text: take(end),
                after: (change.result.as_deref()).map(|r| r.iter().map(|p| p.text.as_str())),
                runs: scope.runs(change, before.is_empty(), path),
                marks: (before.iter().copied().flat_map(marks_of))
                    .chain(scope.marks(change.chars.clone(), start, path))
                    .chain(after.iter().copied().flat_map(marks_of)),
                rule: None,
                ordinal: change.ordinal,
                plain: offset + start..offset + end,
            });
        }
        sample.same(rest);
    }
}

/// Drops the first or the last `chars` characters of `result`.
fn drop_chars(result: &mut Vec<Piece>, chars: usize, first: bool) {
    let length: usize = result.iter().map(|p| p.text.chars().count()).sum();
    let kept = if first {
        chars..length
    } else {
        0..length - chars
    };
    let mut at = 0;
    for piece in result.iter_mut() {
        piece.text.retain(|_| {
            at += 1;
            kept.contains(&(at - 1))
        });
    }
    result.retain(|piece| !piece.text.is_empty());
}

impl Scope<'_> {
    /// Whether text at `place` is plain text, which preformatted lines are laid out from.
    fn is_plain(&self, place: Place) -> bool {
        match place {
            Place::List(_) => true,
            Place::Leaf(leaf) => matches!(self.leaf(leaf).inline, Inline::Text(_)),
            Place::TypedBreak => false,
        }
    }

    /// Where `chars` stand in the plain text of the run.
    fn run_offsets(&self, chars: Range<usize>) -> Range<usize> {
        let last = chars.end - 1;
        let width: usize = (self.text_of(last..chars.end).chars())
            .map(char::len_utf16)
            .sum();
        self.chars[chars.start].run_offset..self.chars[last].run_offset + width
    }

    /// The marks of `chars`, addressed from their block by `path`. Each comes with the UTF-16 units
    /// between it and `from` in the plain text of the run.
    fn marks(
        &self,
        chars: Range<usize>,
        from: usize,
        path: &[usize],
    ) -> impl Iterator<Item = (usize, DiffMark)> + Clone {
        self.by_leaf(chars).map(move |(leaf, chars)| {
            let start = self.chars[chars.start].leaf_offset;
            let at = self.run_offsets(chars);
            let mark = DiffMark {
                leaf: [path, &self.leaf(leaf).path].concat(),
                start,
                end: start + at.len(),
            };
            (at.start - from, mark)
        })
    }

    /// Where the result of `change` goes, addressed from its block by `path`. Nothing is listed when
    /// its first mark is in the leaf that shows all of it, or on the line break it takes the place
    /// of. `first` tells that the change itself has that mark.
    fn runs(
        &self,
        change: &Change,
        first: bool,
        path: &[usize],
    ) -> impl Iterator<Item = DiffRun> + Clone {
        let result = change.result.as_deref().unwrap_or_default();
        let place = self.place_of(change.chars.start);
        let listed = match result {
            [only] if first && only.place == place => &[],
            _ => result,
        };
        listed.iter().map(move |piece| {
            let inner = match piece.place {
                Place::Leaf(leaf) => &self.leaf(leaf).path,
                Place::List(list) => &self.lists[list as usize].path,
                Place::TypedBreak => &self.lists[0].path,
            };
            DiffRun {
                path: [path, inner].concat(),
                text: piece.text.clone(),
                line_break: self.is_break(piece.place),
            }
        })
    }
}
