//! Grouped print-prep word & scan-artifact review across a book's prose.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::edit::nodes_in_scope;
use crate::error::SessionError;
use crate::model::{Block, Inline, LiteraryNode, NodeId, Work};
use crate::policy::{MAX_WORD_OCCURRENCES_PAGE, MAX_WORD_REVIEW_GROUPS_PAGE};

use super::dict::LoadedDictionary;

fn default_true() -> bool {
    true
}

fn default_groups_limit() -> usize {
    50
}

fn default_occurrences_limit() -> usize {
    25
}

/// Top-level category of a flagged item in Review Words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WordReviewCategory {
    Artifact,
    UnknownWord,
}

/// Specific reason an item was flagged so the UI can explain it clearly without guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WordReviewReason {
    /// Letters and digits fused in one token (`1t`, `l0ve`, `0f`), typical of OCR errors.
    MixedDigit,
    /// Literal hyphen followed by a space inside prose (`para- graph`), typical of line-wrap scans.
    BrokenHyphen,
    /// Explicit digital/ebook/Gutenberg remnant (`etext`, `pgdp`, bare `www.` / `http://`).
    SourceMarker,
    /// Word not recognized by the active Hunspell dictionary.
    UnknownWord,
}

/// Request options for [`review_words`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct WordReviewOptions {
    #[serde(default)]
    pub scope_node_ids: Option<Vec<NodeId>>,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_artifacts: bool,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_source_markers: bool,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_unknown_words: bool,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub offset: usize,
    #[serde(default = "default_groups_limit")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub limit: usize,
    #[serde(default)]
    pub filter: Option<String>,
}

impl Default for WordReviewOptions {
    fn default() -> Self {
        Self {
            scope_node_ids: None,
            include_artifacts: true,
            include_source_markers: true,
            include_unknown_words: true,
            offset: 0,
            limit: default_groups_limit(),
            filter: None,
        }
    }
}

/// Context snippet around one occurrence, split cleanly into prefix/matched/suffix strings
/// so UI rendering never depends on UTF-8 vs UTF-16 offset conversion.
/// `block_index` is `None` when the match is in the chapter/section title and `Some(idx)` for a block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordReviewSample {
    pub node_id: NodeId,
    pub chapter_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// One grouped entry in Review Words (e.g. `Cthulhu · 47 occurrences`).
/// `key` is the canonical lookup key used for accepting the word or listing its occurrences;
/// `word` is the representative spelling shown to the binder; `whole_word_replaceable` indicates
/// whether standard whole-word Find & Replace matches this token cleanly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordReviewGroup {
    pub key: String,
    pub word: String,
    pub category: WordReviewCategory,
    pub reason: WordReviewReason,
    pub count: usize,
    pub suggestions: Vec<String>,
    pub sample: WordReviewSample,
    pub whole_word_replaceable: bool,
}

/// Paginated Review Words report returned by `CoreCommand::ReviewWords`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordReviewReport {
    pub state_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub book_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dictionary_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dictionary_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dictionary_language: Option<String>,
    pub total_words_scanned: usize,
    pub total_groups: usize,
    pub total_occurrences: usize,
    pub artifact_groups: usize,
    pub unknown_groups: usize,
    pub accepted_count: usize,
    pub skipped_code_blocks: usize,
    pub groups: Vec<WordReviewGroup>,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
}

/// One occurrence row returned by [`list_word_occurrences`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordOccurrenceItem {
    pub node_id: NodeId,
    pub chapter_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Paginated occurrences of one grouped word or artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordOccurrencesReport {
    pub state_version: u64,
    pub key: String,
    pub reason: WordReviewReason,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub items: Vec<WordOccurrenceItem>,
}

/// Ebook/Gutenberg/digital source markers that almost never belong in a printed paper book.
const SOURCE_MARKER_WORDS: &[&str] = &[
    "etext",
    "etexts",
    "ebook",
    "ebooks",
    "pgdp",
    "gutenberg",
    "transcriber",
    "transcribers",
    "proofreader",
    "proofreaders",
    "epub",
    "mobipocket",
    "kindle",
];

/// Conjunctions and prepositions that legitimately follow a suspended hyphen (`pre- and post-`).
const SUSPENDED_HYPHEN_FOLLOWERS: &[&str] = &[
    "and", "or", "to", "nor", "vs", "versus", "und", "oder", "bis", "et", "ou", "e", "o", "y",
];

/// Units and standard alphanumeric suffixes that legitimately follow digits (`20mm`, `1st`, `1990s`).
const DIGIT_SUFFIX_ALLOWLIST: &[&str] = &[
    "st", "nd", "rd", "th", "s", "d", "k", "x", "h", "m", "g", "l", "mm", "cm", "km", "dm", "um",
    "nm", "in", "ft", "yd", "mi", "pt", "px", "em", "ex", "vw", "vh", "dpi", "ppi", "gsm", "kg",
    "mg", "ml", "dl", "cl", "oz", "lb", "lbs", "am", "pm", "min", "sec", "ms", "us", "ns", "hz",
    "khz", "mhz", "ghz", "kb", "mb", "gb", "tb", "kib", "mib", "gib", "mph", "kph", "kmh", "deg",
    "er", "re", "me", "eme", "ème", "º", "ª", "a", "b", "c",
];

/// Common short letter-then-digit codes (`A4`, `A5`, `B5`, `H2O`, `CO2`, `MP3`, `MP4`, `3D`, `4K`).
const ALPHA_DIGIT_ALLOWLIST: &[&str] = &[
    "a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "b0", "b1", "b2", "b3", "b4", "b5", "b6", "c4",
    "c5", "c6", "h2o", "co2", "o2", "n2", "mp3", "mp4", "utf8", "utf16", "u8", "u16", "u32", "u64",
    "i32", "i64", "f32", "f64", "v1", "v2", "v3", "w3c", "b2b", "b2c", "p2p", "3d", "2d", "4k",
    "8k",
];

fn is_roman_numeral(word: &str) -> bool {
    if word.is_empty() || word.len() > 15 {
        return false;
    }
    if !word
        .bytes()
        .all(|b| matches!(b, b'I' | b'V' | b'X' | b'L' | b'C' | b'D' | b'M'))
    {
        return false;
    }
    // Single 'I' is a word, multi-letter uppercase Roman numerals (II..MMMCMXCIX) are standard.
    word.len() >= 2
}

fn is_mixed_digit_artifact(token: &str) -> bool {
    let has_alpha = token.chars().any(char::is_alphabetic);
    let has_digit = token.chars().any(|c| c.is_ascii_digit());
    if !(has_alpha && has_digit) {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if ALPHA_DIGIT_ALLOWLIST.contains(&lower.as_str()) {
        return false;
    }
    // Leading digits followed purely by an allowlisted ordinal/unit/decade suffix (`20mm`, `1990s`, `21st`).
    let digit_end = lower.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_end > 0 {
        let rest = &lower[digit_end..];
        if DIGIT_SUFFIX_ALLOWLIST.contains(&rest) {
            return false;
        }
        // Decades/ordinals with apostrophe (`'90s`) handled by stripping leading apostrophe earlier.
    }
    // Single letter prefix + pure digits (e.g. `p12`, `v2`, `B52`, `F1`, `M1`)? Keep `1t`, `0f`, `l0ve` flagged!
    // Only exempt uppercase code + 2+ digits? Better to flag short lowercase OCR traps like `1t`, `l0ve`, `0f`.
    true
}

fn is_source_marker_word(lower: &str) -> bool {
    SOURCE_MARKER_WORDS.contains(&lower)
}

fn is_url_token(slice: &str) -> bool {
    let lower = slice.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.")
}

fn is_accepted(token_nfc: &str, accepted: &BTreeSet<String>) -> bool {
    if accepted.is_empty() {
        return false;
    }
    if accepted.contains(token_nfc) {
        return true;
    }
    let lower: String = token_nfc.chars().flat_map(char::to_lowercase).collect();
    if accepted.contains(&lower) {
        return true;
    }
    // If the user accepted a Title-Case proper noun (`Cthulhu`), also accept ALL-CAPS (`CTHULHU`).
    let is_all_caps = token_nfc.chars().any(char::is_alphabetic)
        && token_nfc
            .chars()
            .filter(|c| c.is_alphabetic())
            .all(char::is_uppercase);
    if is_all_caps {
        let mut chars = lower.chars();
        if let Some(first) = chars.next() {
            let title: String = first.to_uppercase().chain(chars).collect();
            if accepted.contains(&title) {
                return true;
            }
        }
    }
    false
}

/// Checks a single NFC-normalized word against `dict`, handling curly apostrophes (`’` -> `'`),
/// ALL-CAPS headings, and creative literary hyphenated compounds (`moon-lit`).
fn check_with_dictionary(dict: &LoadedDictionary, token_nfc: &str) -> bool {
    if dict.check(token_nfc) {
        return true;
    }
    let straight = if token_nfc.contains('\u{2019}') {
        Some(token_nfc.replace('\u{2019}', "'"))
    } else {
        None
    };
    if let Some(ref s) = straight
        && dict.check(s)
    {
        return true;
    }
    let probe = straight.as_deref().unwrap_or(token_nfc);
    // ALL-CAPS words (headings, placards, acronyms): also check Title Case and lowercase.
    let alpha_count = probe.chars().filter(|c| c.is_alphabetic()).count();
    if alpha_count >= 2
        && probe
            .chars()
            .filter(|c| c.is_alphabetic())
            .all(char::is_uppercase)
    {
        let lower: String = probe.chars().flat_map(char::to_lowercase).collect();
        if dict.check(&lower) {
            return true;
        }
        let mut chars = lower.chars();
        if let Some(first) = chars.next() {
            let title: String = first.to_uppercase().chain(chars).collect();
            if dict.check(&title) {
                return true;
            }
        }
    }
    // Hyphenated compound fallback (`pale-faced`, `moon-lit`): valid when every piece is valid.
    if probe.contains('-') {
        let parts: Vec<&str> = probe.split('-').filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2
            && parts
                .iter()
                .all(|part| part.chars().count() >= 1 && check_single_part(dict, part))
        {
            return true;
        }
    }
    false
}

fn check_single_part(dict: &LoadedDictionary, part: &str) -> bool {
    if dict.check(part) {
        return true;
    }
    if part.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let lower: String = part.chars().flat_map(char::to_lowercase).collect();
    dict.check(&lower)
}

fn snippet_around(text: &str, start: usize, end: usize) -> (String, String, String) {
    const CONTEXT_CHARS: usize = 40;
    let before_raw = &text[..start];
    let matched = text[start..end].to_string();
    let after_raw = &text[end..];

    let before_chars: Vec<char> = before_raw.chars().collect();
    let before = if before_chars.len() > CONTEXT_CHARS {
        let tail: String = before_chars[before_chars.len() - CONTEXT_CHARS..]
            .iter()
            .collect();
        format!("…{tail}")
    } else {
        before_raw.to_string()
    };

    let after_chars: Vec<char> = after_raw.chars().collect();
    let after = if after_chars.len() > CONTEXT_CHARS {
        let head: String = after_chars[..CONTEXT_CHARS].iter().collect();
        format!("{head}…")
    } else {
        after_raw.to_string()
    };

    (before, matched, after)
}

/// Extracts plain prose text from inline AST, skipping `Inline::Code` and ruby `<rt>` readings
/// (keeping base `<rb>` text), and collecting footnote text into `extra_segments`.
fn extract_prose_from_inlines(inlines: &[Inline], out: &mut String, footnotes: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => out.push_str(s),
            Inline::Emphasis(inner) | Inline::Strong(inner) => {
                extract_prose_from_inlines(inner, out, footnotes);
            }
            Inline::Ruby { base, .. } => out.push_str(base),
            Inline::LineBreak => out.push(' '),
            Inline::Footnote(note_inlines) => {
                let mut note = String::new();
                extract_prose_from_inlines(note_inlines, &mut note, footnotes);
                if !note.trim().is_empty() {
                    footnotes.push(note);
                }
            }
        }
    }
}

fn collect_block_prose(
    block: &Block,
    out_segments: &mut Vec<String>,
    skipped_code_blocks: &mut usize,
) {
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            let mut text = String::new();
            let mut notes = Vec::new();
            extract_prose_from_inlines(content, &mut text, &mut notes);
            if !text.trim().is_empty() {
                out_segments.push(text);
            }
            out_segments.extend(notes);
        }
        Block::BlockQuote(inner) => {
            for child in inner {
                collect_block_prose(child, out_segments, skipped_code_blocks);
            }
        }
        Block::List { items, .. } => {
            for item in items {
                let mut text = String::new();
                let mut notes = Vec::new();
                extract_prose_from_inlines(item, &mut text, &mut notes);
                if !text.trim().is_empty() {
                    out_segments.push(text);
                }
                out_segments.extend(notes);
            }
        }
        Block::Table { headers, rows } => {
            for cell in headers.iter().chain(rows.iter().flatten()) {
                let mut text = String::new();
                let mut notes = Vec::new();
                extract_prose_from_inlines(cell, &mut text, &mut notes);
                if !text.trim().is_empty() {
                    out_segments.push(text);
                }
                out_segments.extend(notes);
            }
        }
        Block::Image {
            caption: Some(caption),
            ..
        } => {
            if !caption.trim().is_empty() {
                out_segments.push(caption.clone());
            }
        }
        Block::Preformatted { .. } => {
            *skipped_code_blocks += 1;
        }
        Block::Image { caption: None, .. } | Block::SceneBreak => {}
    }
}

#[derive(Debug, Clone)]
struct Hit {
    key: String,
    word: String,
    category: WordReviewCategory,
    reason: WordReviewReason,
    whole_word_replaceable: bool,
    start: usize,
    end: usize,
    auto_suggestion: Option<String>,
}

/// Scans one prose string for URLs/source markers, broken hyphens, mixed-digit OCR artifacts,
/// and dictionary-unknown words, avoiding overlapping double-reports.
fn scan_segment(
    text: &str,
    dict: Option<&LoadedDictionary>,
    accepted: &BTreeSet<String>,
    include_artifacts: bool,
    include_source_markers: bool,
    include_unknown_words: bool,
    total_words_scanned: &mut usize,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut masked: Vec<(usize, usize)> = Vec::new();

    // 1. Detect bare URLs and email addresses so they never spam unknown-word fragments.
    let mut idx = 0;
    while idx < text.len() {
        let rest = &text[idx..];
        let next_ws = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let chunk = &rest[..next_ws];
        let trimmed = chunk.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | '“' | '”' | '.' | ',' | ';' | ':'
            )
        });
        if !trimmed.is_empty() && (is_url_token(trimmed) || is_email_like(trimmed)) {
            let rel_start = chunk.find(trimmed).unwrap_or(0);
            let abs_start = idx + rel_start;
            let abs_end = abs_start + trimmed.len();
            masked.push((abs_start, abs_end));
            if include_source_markers && is_url_token(trimmed) && !is_accepted(trimmed, accepted) {
                hits.push(Hit {
                    key: trimmed.to_ascii_lowercase(),
                    word: trimmed.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::SourceMarker,
                    whole_word_replaceable: false,
                    start: abs_start,
                    end: abs_end,
                    auto_suggestion: None,
                });
            }
        }
        idx += next_ws;
        while idx < text.len() {
            let ch = text[idx..].chars().next().unwrap();
            if ch.is_whitespace() {
                idx += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    let is_masked =
        |s: usize, e: usize, ranges: &[(usize, usize)]| ranges.iter().any(|&(a, b)| s < b && e > a);

    // 2. Broken hyphenated line-wraps (`para- graph`).
    if include_artifacts {
        for (dash_idx, _) in text.match_indices("- ") {
            if dash_idx == 0 || dash_idx + 2 >= text.len() {
                continue;
            }
            let left_slice = &text[..dash_idx];
            let left_len: usize = left_slice
                .chars()
                .rev()
                .take_while(|c| c.is_alphabetic())
                .map(char::len_utf8)
                .sum();
            let right_slice = &text[dash_idx + 2..];
            let right_len: usize = right_slice
                .chars()
                .take_while(|c| c.is_alphabetic())
                .map(char::len_utf8)
                .sum();
            if left_len == 0 || right_len == 0 {
                continue;
            }
            let start = dash_idx - left_len;
            let end = dash_idx + 2 + right_len;
            // Ensure whole word boundaries on both ends.
            let left_char_before = text[..start].chars().next_back();
            let right_char_after = text[end..].chars().next();
            if left_char_before.is_some_and(|c| c.is_alphanumeric() || c == '-')
                || right_char_after.is_some_and(|c| c.is_alphanumeric() || c == '-')
            {
                continue;
            }
            if is_masked(start, end, &masked) {
                continue;
            }
            let left_word = &text[start..dash_idx];
            let right_word = &text[dash_idx + 2..end];
            if left_word.chars().count() < 2 || right_word.chars().count() < 2 {
                continue;
            }
            let right_lower: String = right_word.chars().flat_map(char::to_lowercase).collect();
            if SUSPENDED_HYPHEN_FOLLOWERS.contains(&right_lower.as_str()) {
                continue;
            }
            let matched = &text[start..end];
            if is_accepted(matched, accepted) {
                masked.push((start, end));
                continue;
            }
            let joined = format!("{left_word}{right_word}");
            let joined_nfc: String = joined.nfc().collect();
            let auto_suggestion = if let Some(d) = dict {
                if check_with_dictionary(d, &joined_nfc) {
                    Some(joined)
                } else {
                    let hyphenated = format!("{left_word}-{right_word}");
                    let hyph_nfc: String = hyphenated.nfc().collect();
                    check_with_dictionary(d, &hyph_nfc).then_some(hyphenated)
                }
            } else {
                Some(joined)
            };
            // Only flag when either no dictionary is loaded OR the joined/hyphenated word is valid
            // OR one of the fragments is NOT a valid standalone word (avoids flagging intentional
            // compound lists like `twenty- five`? Wait: `twenty- five` IS a broken hyphen!).
            let left_nfc: String = left_word.nfc().collect();
            let right_nfc: String = right_word.nfc().collect();
            let suspicious = match dict {
                None => true,
                Some(d) => {
                    auto_suggestion.is_some()
                        || !check_with_dictionary(d, &left_nfc)
                        || !check_with_dictionary(d, &right_nfc)
                }
            };
            if suspicious {
                masked.push((start, end));
                let key: String = matched.nfc().flat_map(char::to_lowercase).collect();
                hits.push(Hit {
                    key,
                    word: matched.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::BrokenHyphen,
                    whole_word_replaceable: false,
                    start,
                    end,
                    auto_suggestion,
                });
            }
        }
    }

    // 3. Collect Unicode words, joining internal hyphens (`well-known`, `fazê-lo`).
    let raw_words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    let mut i = 0;
    while i < raw_words.len() {
        let (mut start, mut slice) = raw_words[i];
        let mut end = start + slice.len();
        // Join adjacent word tokens connected by a single ASCII hyphen `-` with no whitespace.
        while i + 1 < raw_words.len() {
            let (next_start, next_slice) = raw_words[i + 1];
            if next_start == end + 1
                && text.as_bytes().get(end) == Some(&b'-')
                && slice.chars().any(char::is_alphabetic)
                && next_slice.chars().any(char::is_alphabetic)
            {
                end = next_start + next_slice.len();
                slice = &text[start..end];
                i += 1;
            } else {
                break;
            }
        }
        i += 1;

        // Trim leading/trailing apostrophes/hyphens/underscores.
        let trimmed = slice.trim_matches(|c: char| matches!(c, '\'' | '\u{2019}' | '-' | '_'));
        if trimmed.is_empty() {
            continue;
        }
        let rel = slice.find(trimmed).unwrap_or(0);
        start += rel;
        end = start + trimmed.len();

        if is_masked(start, end, &masked) {
            continue;
        }
        if !trimmed.chars().any(char::is_alphabetic) {
            continue;
        }
        *total_words_scanned += 1;

        let nfc: String = trimmed.nfc().collect();
        if is_accepted(&nfc, accepted) {
            continue;
        }

        let lower: String = nfc.chars().flat_map(char::to_lowercase).collect();

        // Source/ebook markers (`etext`, `pgdp`, `gutenberg`, etc.)
        if include_source_markers && is_source_marker_word(&lower) {
            hits.push(Hit {
                key: lower,
                word: trimmed.to_string(),
                category: WordReviewCategory::Artifact,
                reason: WordReviewReason::SourceMarker,
                whole_word_replaceable: true,
                start,
                end,
                auto_suggestion: None,
            });
            continue;
        }

        // Mixed-digit OCR artifacts (`1t`, `l0ve`, `0f`)
        if include_artifacts && is_mixed_digit_artifact(&nfc) {
            hits.push(Hit {
                key: lower,
                word: trimmed.to_string(),
                category: WordReviewCategory::Artifact,
                reason: WordReviewReason::MixedDigit,
                whole_word_replaceable: true,
                start,
                end,
                auto_suggestion: None,
            });
            continue;
        }

        // Hunspell unknown words
        if include_unknown_words && let Some(d) = dict {
            if nfc.chars().count() < 2 || is_roman_numeral(&nfc) {
                continue;
            }
            if nfc.chars().any(|c| c.is_ascii_digit()) {
                // Allowlisted numeric codes (`20mm`, `1st`, `A4`) should not fall through as typos.
                continue;
            }
            if !check_with_dictionary(d, &nfc) {
                hits.push(Hit {
                    key: lower,
                    word: trimmed.to_string(),
                    category: WordReviewCategory::UnknownWord,
                    reason: WordReviewReason::UnknownWord,
                    whole_word_replaceable: true,
                    start,
                    end,
                    auto_suggestion: None,
                });
            }
        }
    }

    hits
}

fn is_email_like(s: &str) -> bool {
    if let Some((local, domain)) = s.split_once('@') {
        !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    } else {
        false
    }
}

struct GroupAccum {
    key: String,
    reason: WordReviewReason,
    category: WordReviewCategory,
    count: usize,
    all_capitalized: bool,
    display_word: String,
    sample: WordReviewSample,
    whole_word_replaceable: bool,
    auto_suggestion: Option<String>,
}

fn starts_uppercase(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(char::is_uppercase)
}

fn collect_node_segments(
    node: &LiteraryNode,
    skipped_code_blocks: &mut usize,
) -> Vec<(Option<usize>, String)> {
    let mut out = Vec::new();
    if !node.title.trim().is_empty() {
        out.push((None, node.title.clone()));
    }
    for (bidx, block) in node.blocks.iter().enumerate() {
        let mut segs = Vec::new();
        collect_block_prose(block, &mut segs, skipped_code_blocks);
        for seg in segs {
            out.push((Some(bidx), seg));
        }
    }
    out
}

fn collect_scoped_nodes<'a>(
    work: &'a Work,
    scope_node_ids: Option<&[NodeId]>,
    excluded_node_ids: &BTreeSet<NodeId>,
) -> Result<Vec<&'a LiteraryNode>, SessionError> {
    let expanded =
        nodes_in_scope(work, scope_node_ids, false).map_err(SessionError::InvalidInput)?;
    let allow_set: Option<HashSet<NodeId>> =
        expanded.as_ref().map(|ids| ids.iter().copied().collect());
    // When reviewing the whole book or a multi-node scope, skip excluded boilerplate nodes.
    // When targeting one specific chapter explicitly, still let the binder inspect it.
    let skip_excluded = match &expanded {
        None => true,
        Some(ids) => ids.len() > 1,
    };
    fn walk<'a>(
        nodes: &'a [LiteraryNode],
        allow: Option<&HashSet<NodeId>>,
        excluded: &BTreeSet<NodeId>,
        skip_excluded: bool,
        out: &mut Vec<&'a LiteraryNode>,
    ) {
        for node in nodes {
            let in_scope = allow.is_none_or(|set| set.contains(&node.id));
            let is_excluded = skip_excluded && excluded.contains(&node.id);
            if in_scope && !is_excluded {
                out.push(node);
            }
            if !node.children.is_empty() {
                walk(&node.children, allow, excluded, skip_excluded, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &work.tree,
        allow_set.as_ref(),
        excluded_node_ids,
        skip_excluded,
        &mut out,
    );
    Ok(out)
}

/// Scans included prose in `scope_node_ids` (or the whole work) and returns a bounded,
/// prioritized, paginated [`WordReviewReport`].
#[allow(clippy::too_many_arguments)]
pub fn review_words(
    work: &Work,
    excluded_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    book_language: Option<String>,
    state_version: u64,
    options: &WordReviewOptions,
) -> Result<WordReviewReport, SessionError> {
    let scoped_nodes =
        collect_scoped_nodes(work, options.scope_node_ids.as_deref(), excluded_node_ids)?;
    let mut total_words_scanned = 0usize;
    let mut skipped_code_blocks = 0usize;
    let mut groups: HashMap<(WordReviewReason, String), GroupAccum> = HashMap::new();

    for node in scoped_nodes {
        let segments = collect_node_segments(node, &mut skipped_code_blocks);
        for (block_index, text) in segments {
            let hits = scan_segment(
                &text,
                dict,
                accepted_words,
                options.include_artifacts,
                options.include_source_markers,
                options.include_unknown_words,
                &mut total_words_scanned,
            );
            for hit in hits {
                let gkey = (hit.reason, hit.key.clone());
                match groups.get_mut(&gkey) {
                    Some(acc) => {
                        acc.count += 1;
                        if !starts_uppercase(&hit.word) {
                            acc.all_capitalized = false;
                            // Prefer lowercase representative when the word appears mid-sentence.
                            if starts_uppercase(&acc.display_word) {
                                acc.display_word = hit.word;
                            }
                        }
                        if acc.auto_suggestion.is_none() {
                            acc.auto_suggestion = hit.auto_suggestion;
                        }
                    }
                    None => {
                        let (before, matched, after) = snippet_around(&text, hit.start, hit.end);
                        groups.insert(
                            gkey,
                            GroupAccum {
                                key: hit.key,
                                reason: hit.reason,
                                category: hit.category,
                                count: 1,
                                all_capitalized: starts_uppercase(&hit.word),
                                display_word: hit.word,
                                sample: WordReviewSample {
                                    node_id: node.id,
                                    chapter_title: node.title.clone(),
                                    block_index,
                                    before,
                                    matched,
                                    after,
                                },
                                whole_word_replaceable: hit.whole_word_replaceable,
                                auto_suggestion: hit.auto_suggestion,
                            },
                        );
                    }
                }
            }
        }
    }

    let filter_lower = options
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.nfc().flat_map(char::to_lowercase).collect::<String>());

    let mut all_groups: Vec<GroupAccum> = groups
        .into_values()
        .filter(|g| {
            filter_lower.as_ref().is_none_or(|q| {
                g.key.contains(q.as_str())
                    || g.display_word
                        .nfc()
                        .flat_map(char::to_lowercase)
                        .collect::<String>()
                        .contains(q.as_str())
            })
        })
        .collect();

    // High-signal ranking:
    // 0: OCR scan artifacts (MixedDigit, BrokenHyphen)
    // 1: Source / ebook markers (`etext`, `pgdp`, URLs)
    // 2: Low-frequency lowercase unknown words (count <= 3, ascending count -> likely typos)
    // 3: Higher-frequency lowercase unknown words (descending count -> archaic forms to accept once)
    // 4: Capitalized / ALL-CAPS unknown words (descending count -> character names to accept once)
    all_groups.sort_by(|a, b| {
        let rank = |g: &GroupAccum| -> (u8, usize) {
            match g.reason {
                WordReviewReason::MixedDigit | WordReviewReason::BrokenHyphen => {
                    (0, usize::MAX - g.count)
                }
                WordReviewReason::SourceMarker => (1, usize::MAX - g.count),
                WordReviewReason::UnknownWord if !g.all_capitalized && g.count <= 3 => (2, g.count),
                WordReviewReason::UnknownWord if !g.all_capitalized => (3, usize::MAX - g.count),
                WordReviewReason::UnknownWord => (4, usize::MAX - g.count),
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.key.cmp(&b.key))
    });

    let total_groups = all_groups.len();
    let total_occurrences: usize = all_groups.iter().map(|g| g.count).sum();
    let artifact_groups = all_groups
        .iter()
        .filter(|g| g.category == WordReviewCategory::Artifact)
        .count();
    let unknown_groups = total_groups.saturating_sub(artifact_groups);

    let limit = options.limit.clamp(1, MAX_WORD_REVIEW_GROUPS_PAGE);
    let offset = options.offset.min(total_groups);
    let end = (offset + limit).min(total_groups);
    let has_more = end < total_groups;

    // Compute suggestions ONLY for the visible paginated slice so 3,000-chapter scans stay fast.
    let page_groups = all_groups
        .into_iter()
        .skip(offset)
        .take(end - offset)
        .map(|g| {
            let mut suggestions = Vec::new();
            if let Some(auto) = g.auto_suggestion {
                suggestions.push(auto);
            } else if g.reason == WordReviewReason::UnknownWord
                && let Some(d) = dict
            {
                suggestions = d.suggest(&g.display_word, 5);
            }
            WordReviewGroup {
                key: if g.all_capitalized && g.reason == WordReviewReason::UnknownWord {
                    g.display_word.clone()
                } else {
                    g.key
                },
                word: g.display_word,
                category: g.category,
                reason: g.reason,
                count: g.count,
                suggestions,
                sample: g.sample,
                whole_word_replaceable: g.whole_word_replaceable,
            }
        })
        .collect();

    Ok(WordReviewReport {
        state_version,
        book_language,
        dictionary_id: dict.map(|d| d.info.id.clone()),
        dictionary_name: dict.map(|d| d.info.name.clone()),
        dictionary_language: dict.and_then(|d| d.info.language.clone()),
        total_words_scanned,
        total_groups,
        total_occurrences,
        artifact_groups,
        unknown_groups,
        accepted_count: accepted_words.len(),
        skipped_code_blocks,
        groups: page_groups,
        offset,
        limit,
        has_more,
    })
}

/// Lists paginated occurrences of one specific flagged group key/reason inside `scope_node_ids`.
#[allow(clippy::too_many_arguments)]
pub fn list_word_occurrences(
    work: &Work,
    excluded_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    state_version: u64,
    scope_node_ids: Option<&[NodeId]>,
    key: &str,
    reason: WordReviewReason,
    offset: usize,
    limit: usize,
) -> Result<WordOccurrencesReport, SessionError> {
    let want_key: String = key.trim().nfc().flat_map(char::to_lowercase).collect();
    let scoped_nodes = collect_scoped_nodes(work, scope_node_ids, excluded_node_ids)?;
    let mut dummy_words = 0usize;
    let mut dummy_code = 0usize;
    let limit = limit.clamp(1, MAX_WORD_OCCURRENCES_PAGE);
    let mut total = 0usize;
    let mut items = Vec::new();
    let mut per_node_seen: BTreeMap<(NodeId, Option<usize>, usize), ()> = BTreeMap::new();

    for node in scoped_nodes {
        let segments = collect_node_segments(node, &mut dummy_code);
        for (block_index, text) in segments {
            let hits = scan_segment(
                &text,
                dict,
                accepted_words,
                reason == WordReviewReason::MixedDigit || reason == WordReviewReason::BrokenHyphen,
                reason == WordReviewReason::SourceMarker,
                reason == WordReviewReason::UnknownWord,
                &mut dummy_words,
            );
            for hit in hits {
                if hit.reason != reason || hit.key != want_key {
                    continue;
                }
                if per_node_seen
                    .insert((node.id, block_index, hit.start), ())
                    .is_some()
                {
                    continue;
                }
                if total >= offset && items.len() < limit {
                    let (before, matched, after) = snippet_around(&text, hit.start, hit.end);
                    items.push(WordOccurrenceItem {
                        node_id: node.id,
                        chapter_title: node.title.clone(),
                        block_index,
                        before,
                        matched,
                        after,
                    });
                }
                total += 1;
            }
        }
    }

    let has_more = offset + items.len() < total;
    Ok(WordOccurrencesReport {
        state_version,
        key: key.to_string(),
        reason,
        total,
        offset,
        limit,
        has_more,
        items,
    })
}

/// Default limit helper for `ListWordOccurrencesArgs`.
pub fn default_word_occurrences_limit() -> usize {
    default_occurrences_limit()
}
