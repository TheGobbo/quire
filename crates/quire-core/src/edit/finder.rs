//! What Find & Replace looks for in a run of text, and what each match becomes.

use std::borrow::Cow;

use regex::Regex;

use super::markup::{MAX_MARKUP_BYTES, check_markup_size};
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
    replace: &'a str,
    whole_word: bool,
    /// References to groups in `replace`, which a literal search has none of.
    references: usize,
}

enum Needle<'a> {
    Literal { find: &'a str, case_sensitive: bool },
    Pattern(Regex),
}

/// A match in the text it was found in, never empty: its characters and its bytes.
#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub start: usize,
    pub end: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

impl<'a> Finder<'a> {
    pub(super) fn new(
        find: &'a str,
        replace: &'a str,
        opts: &ReplaceOptions,
    ) -> Result<Self, EditError> {
        if find.is_empty() {
            return Err(EditError::InvalidInput(
                "find string must not be empty".into(),
            ));
        }
        for (what, text) in [("find", find), ("replace", replace)] {
            let chars = text.chars().count();
            if chars > MAX_FIND_REPLACE_CHARS {
                return Err(EditError::InvalidInput(format!(
                    "{what} text exceeds maximum length of {MAX_FIND_REPLACE_CHARS} characters (got {chars})"
                )));
            }
        }
        if replace.contains('\0') {
            return Err(EditError::InvalidInput(
                "replace text must not contain NUL bytes".into(),
            ));
        }
        let (needle, references) = if opts.regex {
            // `$$` writes a dollar sign, so only the other ones can repeat text.
            let references = replace.split("$$").map(|s| s.matches('$').count()).sum();
            let pattern = pattern::compile(find, opts.case_sensitive)?;
            (Needle::Pattern(pattern), references)
        } else {
            let case_sensitive = opts.case_sensitive;
            (
                Needle::Literal {
                    find,
                    case_sensitive,
                },
                0,
            )
        };
        Ok(Self {
            needle,
            replace,
            whole_word: opts.whole_word,
            references,
        })
    }

    pub(super) fn is_pattern(&self) -> bool {
        matches!(self.needle, Needle::Pattern(_))
    }

    /// The two texts of a search whose every match is the same one.
    pub(super) fn exact_literal(&self) -> Option<(&'a str, &'a str)> {
        match self.needle {
            Needle::Literal {
                find,
                case_sensitive: true,
            } => Some((find, self.replace)),
            _ => None,
        }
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

    /// The text that replaces `hit`, which [`Self::find`] returned for this `text`.
    pub(super) fn replacement(&self, text: &str, hit: Hit) -> Cow<'a, str> {
        let Needle::Pattern(pattern) = &self.needle else {
            return Cow::Borrowed(self.replace);
        };
        if !self.replace.contains('$') {
            return Cow::Borrowed(self.replace);
        }
        let mut after = String::new();
        if let Some(captures) = pattern.captures_at(text, hit.byte_start) {
            captures.expand(self.replace, &mut after);
        }
        Cow::Owned(after)
    }

    /// The most bytes `hits` become. Exact without references, each of which repeats at most the
    /// whole match.
    pub(super) fn most_inserted(&self, hits: impl Iterator<Item = Hit>) -> i64 {
        hits.map(|hit| {
            let matched = (hit.byte_end - hit.byte_start) as i64;
            self.replace.len() as i64 + self.references as i64 * matched
        })
        .sum()
    }

    /// How many bytes [`Self::most_inserted`] may reach before the edit is refused unbuilt. The
    /// text that references write is measured once built, so its estimate is held to a looser limit.
    pub(super) fn scratch_limit(&self) -> i64 {
        if self.references == 0 {
            MAX_MARKUP_BYTES as i64
        } else {
            MAX_REFERENCE_EXPANSION_BYTES as i64
        }
    }

    /// `text` with `hits` replaced, for a title or caption.
    pub(super) fn replaced(&self, text: &str, hits: &[Hit]) -> String {
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        for &hit in hits {
            out.push_str(&text[copied..hit.byte_start]);
            out.push_str(&self.replacement(text, hit));
            copied = hit.byte_end;
        }
        out.push_str(&text[copied..]);
        out
    }

    /// [`Self::replaced`], refused before references write more than a title or caption can hold.
    pub(super) fn try_replaced(&self, text: &str, hits: &[Hit]) -> Result<String, EditError> {
        let most = self.most_inserted(hits.iter().copied());
        if self.references > 0 && most > self.scratch_limit() {
            check_markup_size(most)?;
        }
        Ok(self.replaced(text, hits))
    }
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
