//! What Find & Replace looks for in a run of text, and what each match becomes.

use std::ops::Range;

use regex::Regex;

use super::markup::MAX_MARKUP_BYTES;
use super::{EditError, ReplaceOptions};
use crate::model::bounds::MAX_FIND_REPLACE_CHARS;
use crate::pattern;
use crate::policy::MAX_REFERENCE_EXPANSION_BYTES;

/// Stands in the text of a run where a note hangs. No match takes it in, and `.` stops at it as at
/// the end of a line.
pub(super) const NOTE_MARK: char = pattern::LINE_END as char;

/// One compiled search. Literal text and patterns differ only here: ordinals, marks, selection and
/// size limits read the same hits.
pub(super) struct Finder<'a> {
    needle: Needle<'a>,
    whole_word: bool,
    /// What each match becomes. A search has nothing to put there and only reports its matches.
    template: Option<Template<'a>>,
}

enum Needle<'a> {
    Literal { find: &'a str, case_sensitive: bool },
    Pattern(Regex),
}

/// A replacement read once, as the text it types and the groups it puts back.
struct Template<'a> {
    parts: Vec<TemplatePart<'a>>,
    /// Bytes every match types.
    typed: usize,
    /// Groups every match puts back, each at most the whole match.
    references: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TemplatePart<'a> {
    Typed(&'a str),
    Group(usize),
}

/// One stretch of what a match becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part<'t> {
    /// Text of the match put back, as its bytes in the searched text.
    Source(Range<usize>),
    Typed(&'t str),
}

/// A match in the text it was found in, never empty: its characters and its bytes.
#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub start: usize,
    pub end: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

impl Hit {
    pub(super) fn bytes(&self) -> usize {
        self.byte_end - self.byte_start
    }
}

impl<'a> Finder<'a> {
    /// `replace` is `None` for a search that only reports its matches.
    pub(super) fn new(
        find: &'a str,
        replace: Option<&'a str>,
        opts: &ReplaceOptions,
    ) -> Result<Self, EditError> {
        if find.is_empty() {
            return Err(EditError::InvalidInput(
                "find string must not be empty".into(),
            ));
        }
        for (what, text) in [("find", find), ("replace", replace.unwrap_or_default())] {
            let chars = text.chars().count();
            if chars > MAX_FIND_REPLACE_CHARS {
                return Err(EditError::InvalidInput(format!(
                    "{what} text exceeds maximum length of {MAX_FIND_REPLACE_CHARS} characters (got {chars})"
                )));
            }
        }
        if replace.is_some_and(|text| text.contains('\0')) {
            return Err(EditError::InvalidInput(
                "replace text must not contain NUL bytes".into(),
            ));
        }
        let case_sensitive = opts.case_sensitive;
        let (needle, parts) = if opts.regex {
            let pattern = pattern::compile(find, case_sensitive)?;
            let parts = replace.map(|text| template_parts(text, &pattern));
            (Needle::Pattern(pattern), parts)
        } else {
            let parts = replace.map(|text| {
                // The very text it finds goes back as it was, formatting included.
                vec![if case_sensitive && find == text {
                    TemplatePart::Group(0)
                } else {
                    TemplatePart::Typed(text)
                }]
            });
            let needle = Needle::Literal {
                find,
                case_sensitive,
            };
            (needle, parts)
        };
        Ok(Self {
            needle,
            whole_word: opts.whole_word,
            template: parts.map(Template::new),
        })
    }

    /// Whether this only reports matches, without a replacement for them.
    pub(super) fn is_search(&self) -> bool {
        self.template.is_none()
    }

    pub(super) fn is_pattern(&self) -> bool {
        matches!(self.needle, Needle::Pattern(_))
    }

    /// Fast pre-check, so a run without a match skips every allocation.
    pub(super) fn may_match(&self, text: &str) -> bool {
        match &self.needle {
            Needle::Literal {
                find,
                case_sensitive,
            } => may_contain(text, find, *case_sensitive),
            Needle::Pattern(pattern) => pattern.is_match(text),
        }
    }

    pub(super) fn find(&self, text: &str) -> Vec<Hit> {
        let pattern = match &self.needle {
            Needle::Literal {
                find,
                case_sensitive,
            } => {
                let ranges = find_match_char_ranges(text, find, *case_sensitive, self.whole_word);
                if ranges.is_empty() {
                    return Vec::new();
                }
                let bytes: Vec<usize> = text
                    .char_indices()
                    .map(|(byte, _)| byte)
                    .chain([text.len()])
                    .collect();
                return ranges
                    .into_iter()
                    .map(|(start, end)| Hit {
                        start,
                        end,
                        byte_start: bytes[start],
                        byte_end: bytes[end],
                    })
                    .collect();
            }
            Needle::Pattern(pattern) => pattern,
        };
        let mut hits = Vec::new();
        let (mut chars, mut bytes) = (0, 0);
        for found in pattern.find_iter(text) {
            // `^`, `\b` or `a*` can match between two characters, where there is nothing to replace.
            let (Some(first), Some(last)) = (
                found.as_str().chars().next(),
                found.as_str().chars().next_back(),
            ) else {
                continue;
            };
            let start = chars + text[bytes..found.start()].chars().count();
            let end = start + found.as_str().chars().count();
            (chars, bytes) = (end, found.end());
            let before = text[..found.start()].chars().next_back();
            let after = text[found.end()..].chars().next();
            if !self.whole_word || on_word_edges(before, first, last, after) {
                hits.push(Hit {
                    start,
                    end,
                    byte_start: found.start(),
                    byte_end: found.end(),
                });
            }
        }
        hits
    }

    /// What `hit`, which [`Self::find`] returned for this `text`, becomes. A group that took no
    /// part in the match puts nothing back.
    pub(super) fn replacement(&self, text: &str, hit: Hit) -> impl Iterator<Item = Part<'a>> {
        let parts = self.template.as_ref().map_or(&[][..], |t| &t.parts);
        let captures = match &self.needle {
            Needle::Pattern(pattern)
                if (parts.iter()).any(|p| matches!(p, TemplatePart::Group(1..))) =>
            {
                pattern.captures_at(text, hit.byte_start)
            }
            _ => None,
        };
        parts.iter().filter_map(move |part| match *part {
            TemplatePart::Typed(text) => Some(Part::Typed(text)),
            TemplatePart::Group(0) => Some(Part::Source(hit.byte_start..hit.byte_end)),
            TemplatePart::Group(group) => {
                let caught = captures.as_ref()?.get(group)?;
                (!caught.is_empty()).then(|| Part::Source(caught.range()))
            }
        })
    }

    /// The most bytes that matches of these `sizes` become. Exact without references, each of which
    /// puts back at most the whole match.
    pub(super) fn most_inserted(&self, sizes: impl Iterator<Item = usize>) -> i64 {
        let Some(template) = &self.template else {
            return 0;
        };
        sizes
            .map(|matched| template.typed as i64 + template.references as i64 * matched as i64)
            .sum()
    }

    /// How many bytes [`Self::most_inserted`] may reach before the edit is refused unbuilt. The
    /// text that references write is measured once built, so its estimate is held to a looser limit.
    pub(super) fn scratch_limit(&self) -> i64 {
        if self.template.as_ref().is_none_or(|t| t.references == 0) {
            MAX_MARKUP_BYTES as i64
        } else {
            MAX_REFERENCE_EXPANSION_BYTES as i64
        }
    }
}

impl<'a> Template<'a> {
    fn new(parts: Vec<TemplatePart<'a>>) -> Self {
        let (mut typed, mut references) = (0, 0);
        for part in &parts {
            match part {
                TemplatePart::Typed(text) => typed += text.len(),
                TemplatePart::Group(_) => references += 1,
            }
        }
        Self {
            parts,
            typed,
            references,
        }
    }
}

/// Reads `$1`, `$name`, `${name}` and `$$` in a replacement as [`regex::Captures::expand`] does: the
/// longest run of ASCII letters, digits and `_` names the group unless braces end it, a dollar
/// sign that names nothing is itself, and a group the pattern does not have writes nothing.
fn template_parts<'a>(replace: &'a str, pattern: &Regex) -> Vec<TemplatePart<'a>> {
    let mut parts = Vec::new();
    let typed = |text: &'a str| (!text.is_empty()).then_some(TemplatePart::Typed(text));
    let mut rest = replace;
    while let Some(at) = rest.find('$') {
        parts.extend(typed(&rest[..at]));
        let (dollar, after) = rest[at..].split_at(1);
        if let Some(after) = after.strip_prefix('$') {
            parts.extend(typed(dollar));
            rest = after;
            continue;
        }
        let named = match after.strip_prefix('{') {
            Some(braced) => braced.split_once('}'),
            None => {
                let end = after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(after.len());
                (end > 0).then(|| after.split_at(end))
            }
        };
        let Some((name, after)) = named else {
            parts.extend(typed(dollar));
            rest = after;
            continue;
        };
        let group = (name.parse().ok())
            .or_else(|| pattern.capture_names().position(|n| n == Some(name)))
            .filter(|&group| group < pattern.captures_len());
        parts.extend(group.map(TemplatePart::Group));
        rest = after;
    }
    parts.extend(typed(rest));
    parts
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a match from `first` to `last` cuts no word. An edge that is not a letter or digit
/// itself never does.
fn on_word_edges(before: Option<char>, first: char, last: char, after: Option<char>) -> bool {
    let joins =
        |edge: char, next: Option<char>| is_word_char(edge) && next.is_some_and(is_word_char);
    !joins(first, before) && !joins(last, after)
}

/// Literal search lowercases one scalar at a time, preserving expansions and source offsets.
/// Unicode SpecialCasing.txt gives final sigma a contextual lowercase form. Fold that form
/// to the same scalar as medial sigma (CaseFolding.txt, U+03C2) even at a substring edge.
fn search_lowercase(ch: char) -> std::char::ToLowercase {
    let ch = if ch == 'ς' { 'σ' } else { ch };
    ch.to_lowercase()
}

fn may_contain(haystack: &str, find: &str, case_sensitive: bool) -> bool {
    if find.is_empty() || haystack.is_empty() {
        return false;
    }
    if case_sensitive {
        return haystack.contains(find);
    }
    if haystack.is_ascii() && find.is_ascii() {
        let fb = find.as_bytes();
        let hb = haystack.as_bytes();
        return hb.len() >= fb.len() && hb.windows(fb.len()).any(|w| w.eq_ignore_ascii_case(fb));
    }
    let folded = |s: &str| s.chars().flat_map(search_lowercase).collect::<String>();
    folded(haystack).contains(&folded(find))
}

/// Returns non-overlapping `(char_start, char_end)` match ranges in `s`, handling Unicode
/// length-changing case folds safely without ever slicing mid-character. With `whole_word`, a
/// match whose edge is a letter or digit must not continue a word on that side.
pub(super) fn find_match_char_ranges(
    s: &str,
    find: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<(usize, usize)> {
    if find.is_empty() || s.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = s.chars().collect();
    let on_word_edges = |start: usize, end: usize| {
        let before = start.checked_sub(1).map(|i| chars[i]);
        on_word_edges(
            before,
            chars[start],
            chars[end - 1],
            chars.get(end).copied(),
        )
    };

    let needle: Vec<char> = if case_sensitive {
        find.chars().collect()
    } else {
        find.chars().flat_map(search_lowercase).collect()
    };
    if needle.is_empty() {
        return Vec::new();
    }
    let mut folded: Vec<char> = Vec::with_capacity(chars.len());
    let mut orig_char_idx: Vec<usize> = Vec::with_capacity(chars.len());
    let mut is_char_start: Vec<bool> = Vec::with_capacity(chars.len());
    let mut is_char_end: Vec<bool> = Vec::with_capacity(chars.len());
    for (ci, &ch) in chars.iter().enumerate() {
        if case_sensitive {
            folded.push(ch);
            orig_char_idx.push(ci);
            is_char_start.push(true);
            is_char_end.push(true);
            continue;
        }
        let lower = search_lowercase(ch);
        let last_idx = lower.len() - 1;
        for (k, lc) in lower.enumerate() {
            folded.push(lc);
            orig_char_idx.push(ci);
            is_char_start.push(k == 0);
            is_char_end.push(k == last_idx);
        }
    }

    let nlen = needle.len();
    let mut ranges = Vec::new();
    let mut fi = 0usize;
    while fi + nlen <= folded.len() {
        if is_char_start[fi] && is_char_end[fi + nlen - 1] && folded[fi..fi + nlen] == needle[..] {
            let range = (orig_char_idx[fi], orig_char_idx[fi + nlen - 1] + 1);
            if !whole_word || on_word_edges(range.0, range.1) {
                ranges.push(range);
                fi += nlen;
                continue;
            }
        }
        fi += 1;
    }
    ranges
}
