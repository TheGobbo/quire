//! Grouped print-prep word & scan-artifact review across a book's prose.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::edit::replace::{ReplaceOptions, SampleWindow, search_text};
use crate::edit::{
    ActiveImageCaption, active_image_caption, counted_title, masked_paired_image_at, nodes_in_scope,
};
use crate::error::SessionError;
use crate::model::{AssetId, Block, ImagePlacement, ImageSpec, Inline, LiteraryNode, NodeId, Work};
use crate::policy::{
    MAX_COUNTED_TITLE_BYTES, MAX_WORD_OCCURRENCES_PAGE, MAX_WORD_REVIEW_GROUPS_PAGE,
    MAX_WORD_REVIEW_TOKEN_BYTES,
};

use super::dict::{LoadedDictionary, canonical_bounded_key, normalize_accepted_word};

pub(crate) fn default_true() -> bool {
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

/// Request options for [`review_words`]. When `defer_group_details` is `true`, omits eager
/// per-group Hunspell `suggestions` (keeping zero-cost broken-hyphen auto-fixes) and skips
/// eager full-book `whole_word_replaceable` checks for the group list so callers can fetch exact
/// details on demand via [`list_word_occurrences`].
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
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub defer_group_details: bool,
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
            defer_group_details: false,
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
/// `key` is the canonical lookup key used for listing occurrences; `word` is the representative
/// spelling shown to the binder; `whole_word_replaceable` indicates whether standard whole-word
/// Find & Replace matches this exact occurrence set cleanly; `acceptable` indicates whether the
/// spelling satisfies accepted-word persistence bounds (`<= MAX_ACCEPTED_WORD_BYTES`).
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
    pub acceptable: bool,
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
/// `change_ordinal` holds the 0-based `ChangeOccurrence.ordinal` inside `(node_id, block_index)`
/// when `whole_word_replaceable` is `true`, targeting this exact match in `ReplaceText`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordOccurrenceItem {
    pub node_id: NodeId,
    pub chapter_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub change_ordinal: Option<usize>,
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Paginated occurrences of one grouped word or artifact, together with its representative
/// spelling, suggestions, whole-word replaceability, and whether any hit touches a shared
/// `caption_override` (requiring full scope during chapter preview dry-runs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WordOccurrencesReport {
    pub state_version: u64,
    pub key: String,
    pub word: String,
    pub reason: WordReviewReason,
    pub suggestions: Vec<String>,
    pub whole_word_replaceable: bool,
    pub has_shared_caption: bool,
    pub acceptable: bool,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub items: Vec<WordOccurrenceItem>,
}

/// Shared category toggles used by both [`review_words`] and [`list_word_occurrences`] so
/// classification and masking never diverge between grouped counts and occurrence listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SegmentScanOptions {
    pub include_artifacts: bool,
    pub include_source_markers: bool,
    pub include_unknown_words: bool,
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

fn is_single_component_mixed_digit_artifact(part: &str) -> bool {
    let has_alpha = part.chars().any(char::is_alphabetic);
    let has_digit = part.chars().any(|c| c.is_ascii_digit());
    if !(has_alpha && has_digit) {
        return false;
    }
    let lower: String = part.chars().flat_map(char::to_lowercase).collect();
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
    }
    true
}

/// Checks whether a token contains fused letter+digit OCR errors (`1t`, `l0ve`, `0f`),
/// evaluating hyphenated components individually so `21st-century` and `A4-sized` pass cleanly.
fn is_mixed_digit_artifact(token: &str) -> bool {
    if !token.chars().any(|c| c.is_ascii_digit()) || !token.chars().any(char::is_alphabetic) {
        return false;
    }
    if token.contains('-') {
        return token
            .split('-')
            .filter(|p| !p.is_empty())
            .any(is_single_component_mixed_digit_artifact);
    }
    is_single_component_mixed_digit_artifact(token)
}

fn is_source_marker_word(lower: &str) -> bool {
    matches!(lower.len(), 4..=12) && SOURCE_MARKER_WORDS.contains(&lower)
}

fn contains_www_ascii_ci(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 4 {
        return false;
    }
    for i in 0..=bytes.len() - 4 {
        if bytes[i + 3] == b'.'
            && (bytes[i] | 0x20) == b'w'
            && (bytes[i + 1] | 0x20) == b'w'
            && (bytes[i + 2] | 0x20) == b'w'
        {
            return true;
        }
    }
    false
}

fn cow_nfc(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.nfc().collect())
    }
}

/// Maximum unique surface forms cached in `WordReviewCache::dict_memo` (~3 MiB worst-case).
const MAX_DICT_MEMO_ENTRIES: usize = 65_536;

/// Maximum total hits retained in `WordReviewCache::snapshot` so pathological books stay bounded.
const MAX_CACHED_SNAPSHOT_HITS: usize = 500_000;

fn check_with_dictionary_memo(
    dict: &LoadedDictionary,
    token_nfc: &str,
    memo: &mut HashMap<String, bool>,
) -> bool {
    if let Some(&ok) = memo.get(token_nfc) {
        return ok;
    }
    let ok = check_with_dictionary(dict, token_nfc);
    if memo.len() < MAX_DICT_MEMO_ENTRIES {
        memo.insert(token_nfc.to_string(), ok);
    }
    ok
}

fn broken_hyphen_suggestion(
    left_word: &str,
    right_word: &str,
    dict: Option<&LoadedDictionary>,
    dict_memo: &mut HashMap<String, bool>,
) -> Option<String> {
    let joined = format!("{left_word}{right_word}");
    match dict {
        Some(d) => {
            let joined_nfc = cow_nfc(&joined);
            if check_with_dictionary_memo(d, &joined_nfc, dict_memo) {
                Some(joined)
            } else {
                let hyphenated = format!("{left_word}-{right_word}");
                let hyph_nfc = cow_nfc(&hyphenated);
                check_with_dictionary_memo(d, &hyph_nfc, dict_memo).then_some(hyphenated)
            }
        }
        None => Some(joined),
    }
}

fn is_url_token(slice: &str) -> bool {
    let lower = slice.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.")
}

fn build_accepted_key_set(accepted_words: &BTreeSet<String>) -> HashSet<String> {
    accepted_words
        .iter()
        .map(|w| canonical_bounded_key(w))
        .collect()
}

/// Checks a single NFC-normalized (soft-hyphen-free) word against `dict`, handling curly
/// apostrophes (`’` -> `'`), ALL-CAPS headings, and hyphenated literary compounds (`moon-lit`).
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
    // Hyphenated compound fallback (`pale-faced`, `moon-lit`, `21st-century`): valid when every piece is valid.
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
    if part.chars().any(|c| c.is_ascii_digit()) && !is_single_component_mixed_digit_artifact(part) {
        return true;
    }
    let lower: String = part.chars().flat_map(char::to_lowercase).collect();
    dict.check(&lower)
}

/// Returns a bounded UTF-8 prefix of `s` at most `max_bytes` long (never splitting a scalar).
fn bounded_token_slice(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Builds a bounded ±40-character snippet around `(start, end)` in O(1) time without scanning
/// the rest of the paragraph, and caps `matched` strictly at 128 chars including ellipsis.
/// Strips internal `\u{200B}` barriers.
fn snippet_around(text: &str, start: usize, end: usize) -> (String, String, String) {
    const CONTEXT_CHARS: usize = 40;
    const MAX_MATCHED_CHARS: usize = 128;
    let before_raw = &text[..start];
    let matched_raw = &text[start..end];
    let matched_clean = matched_raw.replace('\u{200B}', "");
    let matched = match matched_clean.char_indices().nth(MAX_MATCHED_CHARS) {
        Some(_) => {
            let cut = matched_clean
                .char_indices()
                .nth(MAX_MATCHED_CHARS - 1)
                .map(|(idx, _)| idx)
                .unwrap_or(matched_clean.len());
            format!("{}…", &matched_clean[..cut])
        }
        None => matched_clean,
    };
    let after_raw = &text[end..];

    let before = match before_raw.char_indices().rev().nth(CONTEXT_CHARS) {
        Some((idx, _)) => {
            // Take the exact last CONTEXT_CHARS chars (one char after the CONTEXT_CHARS-th from end).
            let mut it = before_raw[idx..].char_indices();
            let _ = it.next();
            let tail_start = it.next().map(|(rel, _)| idx + rel).unwrap_or(start);
            format!("…{}", before_raw[tail_start..].replace('\u{200B}', ""))
        }
        None => before_raw.replace('\u{200B}', ""),
    };

    let after = match after_raw.char_indices().nth(CONTEXT_CHARS) {
        Some((idx, _)) => format!("{}…", after_raw[..idx].replace('\u{200B}', "")),
        None => after_raw.replace('\u{200B}', ""),
    };

    (before, matched, after)
}

struct ExtractedSegment {
    text: String,
    base_order: usize,
    jumps: Vec<(usize, usize)>,
}

fn order_pos_at(base_order: usize, jumps: &[(usize, usize)], byte_offset: usize) -> usize {
    if jumps.is_empty() {
        return base_order + byte_offset;
    }
    let idx = jumps.partition_point(|&(b, _)| b <= byte_offset);
    if idx == 0 {
        base_order + byte_offset
    } else {
        let (jump_byte, order_after) = jumps[idx - 1];
        order_after + (byte_offset - jump_byte)
    }
}

/// Extracts plain prose text from inline AST in true reading order, keeping ruby `<rb>` base text
/// and separating inline footnotes onto their own segments while recording exact `order_pos` jumps
/// so hits across host prose and inline footnotes sort identically to `edit::run_plan`.
fn extract_prose_ordered(
    inlines: &[Inline],
    order_cursor: &mut usize,
) -> (ExtractedSegment, Vec<ExtractedSegment>) {
    fn walk(
        inlines: &[Inline],
        out: &mut String,
        jumps: &mut Vec<(usize, usize)>,
        footnotes: &mut Vec<ExtractedSegment>,
        order_cursor: &mut usize,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    out.push_str(s);
                    *order_cursor += s.len();
                }
                Inline::Emphasis(inner) | Inline::Strong(inner) => {
                    walk(inner, out, jumps, footnotes, order_cursor);
                }
                Inline::Ruby { base, .. } => {
                    out.push_str(base);
                    *order_cursor += base.len();
                }
                Inline::LineBreak => {
                    out.push(' ');
                    *order_cursor += 1;
                }
                Inline::Footnote(note_inlines) => {
                    // Always separate surrounding text (even after whitespace) so no broken-hyphen
                    // pattern or adjacent tokens can bridge a footnote boundary.
                    if !out.is_empty() {
                        out.push('\u{200B}');
                    }
                    let note_idx = footnotes.len();
                    footnotes.push(ExtractedSegment {
                        text: String::new(),
                        base_order: *order_cursor,
                        jumps: Vec::new(),
                    });
                    let mut note_text = String::new();
                    let mut note_jumps = Vec::new();
                    walk(
                        note_inlines,
                        &mut note_text,
                        &mut note_jumps,
                        footnotes,
                        order_cursor,
                    );
                    footnotes[note_idx].text = note_text;
                    footnotes[note_idx].jumps = note_jumps;
                    jumps.push((out.len(), *order_cursor));
                }
            }
        }
    }
    let base_order = *order_cursor;
    let mut text = String::new();
    let mut jumps = Vec::new();
    let mut footnotes = Vec::new();
    walk(inlines, &mut text, &mut jumps, &mut footnotes, order_cursor);
    (
        ExtractedSegment {
            text,
            base_order,
            jumps,
        },
        footnotes,
    )
}

#[allow(clippy::too_many_arguments)]
fn visit_inlines_prose<F>(
    inlines: &[Inline],
    seg_slot: &mut usize,
    order_cursor: &mut usize,
    on_segment: &mut F,
) where
    F: FnMut(usize, &str, usize, &[(usize, usize)], Option<&AssetId>),
{
    if let [Inline::Text(s)] = inlines {
        let slot = *seg_slot;
        *seg_slot += 1;
        let base = *order_cursor;
        *order_cursor += s.len();
        if !s.trim().is_empty() {
            on_segment(slot, s, base, &[], None);
        }
        return;
    }
    let (host, notes) = extract_prose_ordered(inlines, order_cursor);
    let host_slot = *seg_slot;
    *seg_slot += 1;
    if !host.text.trim().is_empty() {
        on_segment(host_slot, &host.text, host.base_order, &host.jumps, None);
    }
    for note in notes {
        let note_slot = *seg_slot;
        *seg_slot += 1;
        if !note.text.trim().is_empty() {
            on_segment(note_slot, &note.text, note.base_order, &note.jumps, None);
        }
    }
}

/// Shared block-prose traversal used identically by both full scanning and on-demand snippet
/// extraction so `seg_slot` indices never drift across shared-caption dedup boundaries.
#[allow(clippy::too_many_arguments)]
fn visit_block_prose<F>(
    node_id: NodeId,
    block: &Block,
    path: &mut Vec<usize>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    seg_slot: &mut usize,
    order_cursor: &mut usize,
    skipped_code_blocks: &mut usize,
    on_segment: &mut F,
) where
    F: FnMut(usize, &str, usize, &[(usize, usize)], Option<&AssetId>),
{
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            visit_inlines_prose(content, seg_slot, order_cursor, on_segment);
        }
        Block::BlockQuote(inner) => {
            for (ci, child) in inner.iter().enumerate() {
                if masked_paired_image_at(node_id, path, inner, ci, image_overrides).is_some() {
                    continue;
                }
                path.push(ci);
                visit_block_prose(
                    node_id,
                    child,
                    path,
                    image_overrides,
                    handled_overrides,
                    seg_slot,
                    order_cursor,
                    skipped_code_blocks,
                    on_segment,
                );
                path.pop();
            }
        }
        Block::List { items, .. } => {
            for item in items {
                visit_inlines_prose(item, seg_slot, order_cursor, on_segment);
            }
        }
        Block::Table { headers, rows } => {
            for cell in headers.iter().chain(rows.iter().flatten()) {
                visit_inlines_prose(cell, seg_slot, order_cursor, on_segment);
            }
        }
        Block::Image {
            asset_id, caption, ..
        } => {
            // Always reserve a slot so `seg_slot` stays invariant to earlier chapters' handled_overrides.
            let slot = *seg_slot;
            *seg_slot += 1;
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            let active = active_image_caption(
                asset_id,
                &occ_key,
                caption.as_deref(),
                image_overrides,
                handled_overrides,
            );
            match active {
                ActiveImageCaption::OccurrenceOverride(text) | ActiveImageCaption::Source(text) => {
                    let base = *order_cursor;
                    *order_cursor += text.len();
                    if !text.trim().is_empty() {
                        on_segment(slot, text, base, &[], None);
                    }
                }
                ActiveImageCaption::Override(text) => {
                    handled_overrides.insert(asset_id.clone());
                    let base = *order_cursor;
                    *order_cursor += text.len();
                    if !text.trim().is_empty() {
                        on_segment(slot, text, base, &[], Some(asset_id));
                    }
                }
                ActiveImageCaption::Hidden | ActiveImageCaption::None => {}
            }
        }
        Block::Preformatted { .. } => {
            *skipped_code_blocks += 1;
        }
        Block::SceneBreak => {}
    }
}

fn snippet_for_hit(
    node: &LiteraryNode,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    hit: CachedHit,
) -> (String, String, String) {
    let Some(bidx) = hit.block_index else {
        if hit.end <= node.title.len() {
            return snippet_around(&node.title, hit.start, hit.end);
        }
        return (String::new(), String::new(), String::new());
    };
    let Some(block) = node.blocks.get(bidx) else {
        return (String::new(), String::new(), String::new());
    };
    let mut path = vec![bidx];
    let mut handled_overrides = HashSet::new();
    let mut seg_slot = 0usize;
    let mut order_cursor = 0usize;
    let mut dummy_code = 0usize;
    let mut found: Option<(String, String, String)> = None;
    visit_block_prose(
        node.id,
        block,
        &mut path,
        image_overrides,
        &mut handled_overrides,
        &mut seg_slot,
        &mut order_cursor,
        &mut dummy_code,
        &mut |slot, text, _, _, _| {
            if slot == hit.seg_slot && found.is_none() && hit.end <= text.len() {
                found = Some(snippet_around(text, hit.start, hit.end));
            }
        },
    );
    found.unwrap_or_default()
}

fn resolve_nodes_by_id<'a>(
    work: &'a Work,
    needed: &HashSet<NodeId>,
) -> HashMap<NodeId, &'a LiteraryNode> {
    let mut out = HashMap::with_capacity(needed.len());
    if needed.is_empty() {
        return out;
    }
    fn walk<'a>(
        nodes: &'a [LiteraryNode],
        needed: &HashSet<NodeId>,
        out: &mut HashMap<NodeId, &'a LiteraryNode>,
    ) {
        for node in nodes {
            if needed.contains(&node.id) {
                out.insert(node.id, node);
                if out.len() == needed.len() {
                    return;
                }
            }
            if !node.children.is_empty() {
                walk(&node.children, needed, out);
                if out.len() == needed.len() {
                    return;
                }
            }
        }
    }
    walk(&work.tree, needed, &mut out);
    out
}

#[derive(Debug, Clone)]
struct Hit {
    key: String,
    word: String,
    category: WordReviewCategory,
    reason: WordReviewReason,
    start: usize,
    end: usize,
    auto_suggestion: Option<String>,
    editor_clean: bool,
}

/// Coalesces a possibly unsorted list of half-open byte ranges into sorted disjoint ranges
/// so ordered cursor queries run in O(1) amortized time.
fn coalesce_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ranges.len() <= 1 {
        return ranges;
    }
    ranges.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges {
        if let Some(last) = out.last_mut()
            && s <= last.1
        {
            if e > last.1 {
                last.1 = e;
            }
            continue;
        }
        out.push((s, e));
    }
    out
}

/// Advances `cursor` in O(1) amortized time over sorted disjoint `ranges` to test whether
/// `[start, end)` overlaps any masked range.
fn overlaps_ordered(
    start: usize,
    end: usize,
    ranges: &[(usize, usize)],
    cursor: &mut usize,
) -> bool {
    while *cursor < ranges.len() && ranges[*cursor].1 <= start {
        *cursor += 1;
    }
    *cursor < ranges.len() && ranges[*cursor].0 < end
}

/// Scans one prose string for URLs/source markers, broken hyphens, mixed-digit OCR artifacts,
/// and dictionary-unknown words in strictly linear O(N) time with zero-allocation ASCII fast
/// paths and dictionary-check memoization.
#[allow(clippy::too_many_arguments)]
fn scan_segment(
    text: &str,
    dict: Option<&LoadedDictionary>,
    dict_memo: &mut HashMap<String, bool>,
    accepted_keys: &HashSet<String>,
    opts: SegmentScanOptions,
    raw_words: &mut Vec<(usize, usize)>,
    total_words_scanned: &mut usize,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut url_email_masks: Vec<(usize, usize)> = Vec::new();

    // 1. Detect bare URLs and email addresses in strictly increasing byte order (fast-skipped when
    //    none of `@`, `://`, or ASCII `www.` can appear in the paragraph).
    if text.contains('@') || text.contains("://") || contains_www_ascii_ci(text) {
        let mut idx = 0;
        while idx < text.len() {
            let rest = &text[idx..];
            let next_ws = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let chunk = &rest[..next_ws];
            let trimmed = chunk.trim_matches(|c: char| {
                matches!(
                    c,
                    '(' | ')'
                        | '['
                        | ']'
                        | '<'
                        | '>'
                        | '"'
                        | '\''
                        | '“'
                        | '”'
                        | '.'
                        | ','
                        | ';'
                        | ':'
                        | '\u{200B}'
                )
            });
            if !trimmed.is_empty() && (is_url_token(trimmed) || is_email_like(trimmed)) {
                let rel_start = chunk.find(trimmed).unwrap_or(0);
                let abs_start = idx + rel_start;
                let abs_end = abs_start + trimmed.len();
                url_email_masks.push((abs_start, abs_end));
                let bounded = bounded_token_slice(trimmed, MAX_WORD_REVIEW_TOKEN_BYTES);
                let key = canonical_bounded_key(bounded);
                if opts.include_source_markers
                    && is_url_token(trimmed)
                    && !accepted_keys.contains(&key)
                {
                    hits.push(Hit {
                        key,
                        word: bounded.to_string(),
                        category: WordReviewCategory::Artifact,
                        reason: WordReviewReason::SourceMarker,
                        start: abs_start,
                        end: abs_end,
                        auto_suggestion: None,
                        editor_clean: false,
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
    }

    // 2. Broken hyphenated line-wraps (`para- graph`), using an ordered cursor over URL masks.
    let mut broken_masks: Vec<(usize, usize)> = Vec::new();
    if opts.include_artifacts && text.contains("- ") {
        let mut url_cursor = 0usize;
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
            let left_char_before = text[..start].chars().next_back();
            let right_char_after = text[end..].chars().next();
            if left_char_before.is_some_and(|c| c.is_alphanumeric() || c == '-')
                || right_char_after.is_some_and(|c| c.is_alphanumeric() || c == '-')
            {
                continue;
            }
            if overlaps_ordered(start, end, &url_email_masks, &mut url_cursor) {
                continue;
            }
            let left_word = &text[start..dash_idx];
            let right_word = &text[dash_idx + 2..end];
            if left_word.len() > 64 || right_word.len() > 64 {
                continue;
            }
            if left_word.chars().count() < 2 || right_word.chars().count() < 2 {
                continue;
            }
            let right_lower: String = right_word.chars().flat_map(char::to_lowercase).collect();
            if SUSPENDED_HYPHEN_FOLLOWERS.contains(&right_lower.as_str()) {
                continue;
            }
            let matched = &text[start..end];
            let key = canonical_bounded_key(matched);
            if accepted_keys.contains(&key) {
                broken_masks.push((start, end));
                continue;
            }
            let auto_suggestion = broken_hyphen_suggestion(left_word, right_word, dict, dict_memo);
            let suspicious = match dict {
                None => true,
                Some(d) => {
                    auto_suggestion.is_some()
                        || !check_with_dictionary_memo(d, &cow_nfc(left_word), dict_memo)
                        || !check_with_dictionary_memo(d, &cow_nfc(right_word), dict_memo)
                }
            };
            if suspicious {
                broken_masks.push((start, end));
                let editor_clean =
                    !matched.contains('\u{00AD}') && on_editor_word_edges(text, start, end);
                hits.push(Hit {
                    key,
                    word: matched.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::BrokenHyphen,
                    start,
                    end,
                    auto_suggestion,
                    editor_clean,
                });
            }
        }
    }

    let all_masks = if broken_masks.is_empty() {
        url_email_masks
    } else if url_email_masks.is_empty() {
        coalesce_ranges(broken_masks)
    } else {
        url_email_masks.extend(broken_masks);
        coalesce_ranges(url_email_masks)
    };

    // 3. Collect Unicode words in O(N), joining internal hyphens (`well-known`, `fazê-lo`,
    //    `21st-century`) and discretionary soft hyphens (`e\u{00AD}text`), using an ordered mask cursor.
    raw_words.clear();
    raw_words.extend(text.unicode_word_indices().map(|(s, w)| (s, s + w.len())));
    let mut mask_cursor = 0usize;
    let mut stack_lower = [0u8; MAX_WORD_REVIEW_TOKEN_BYTES];
    let mut i = 0;
    while i < raw_words.len() {
        let (mut start, mut end) = raw_words[i];
        let mut slice = &text[start..end];
        while i + 1 < raw_words.len() {
            let (next_start, next_end) = raw_words[i + 1];
            let gap = &text[end..next_start];
            let next_slice = &text[next_start..next_end];
            let joins_hyphen = gap == "-"
                && slice.chars().any(char::is_alphanumeric)
                && next_slice.chars().any(char::is_alphanumeric);
            let joins_soft_hyphen = !gap.is_empty() && gap.chars().all(|c| c == '\u{00AD}');
            if joins_hyphen || joins_soft_hyphen {
                end = next_end;
                slice = &text[start..end];
                i += 1;
            } else {
                break;
            }
        }
        i += 1;

        let trimmed = slice.trim_matches(|c: char| {
            matches!(c, '\'' | '\u{2019}' | '-' | '_' | '\u{00AD}' | '\u{200B}')
        });
        if trimmed.is_empty() {
            continue;
        }
        let rel = slice.find(trimmed).unwrap_or(0);
        start += rel;
        end = start + trimmed.len();

        if overlaps_ordered(start, end, &all_masks, &mut mask_cursor) {
            continue;
        }
        let trimmed_is_ascii = trimmed.is_ascii();
        let has_alpha = if trimmed_is_ascii {
            trimmed.bytes().any(|b| b.is_ascii_alphabetic())
        } else {
            trimmed.chars().any(char::is_alphabetic)
        };
        if !has_alpha {
            continue;
        }
        *total_words_scanned += 1;

        let word_display = bounded_token_slice(trimmed, MAX_WORD_REVIEW_TOKEN_BYTES);
        if word_display.is_ascii() {
            // Zero-allocation ASCII fast path: ASCII is already NFC, has no soft hyphens or curly
            // apostrophes, and lowercases directly into the stack buffer.
            let key_src = word_display.trim();
            let mut has_digit = false;
            let mut has_hyphen = false;
            for (slot, &b) in stack_lower.iter_mut().zip(key_src.as_bytes()) {
                *slot = b.to_ascii_lowercase();
                if b.is_ascii_digit() {
                    has_digit = true;
                } else if b == b'-' {
                    has_hyphen = true;
                }
            }
            // SAFETY: every byte copied from ASCII `key_src` after `to_ascii_lowercase` is valid ASCII UTF-8.
            let key_str = std::str::from_utf8(&stack_lower[..key_src.len()]).unwrap_or("");
            if accepted_keys.contains(key_str) {
                continue;
            }
            let editor_clean =
                || trimmed.len() == word_display.len() && on_editor_word_edges(text, start, end);

            if opts.include_source_markers && is_source_marker_word(key_str) {
                hits.push(Hit {
                    key: key_str.to_string(),
                    word: word_display.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::SourceMarker,
                    start,
                    end,
                    auto_suggestion: None,
                    editor_clean: editor_clean(),
                });
                continue;
            }

            if has_digit && opts.include_artifacts && is_mixed_digit_artifact(word_display) {
                hits.push(Hit {
                    key: key_str.to_string(),
                    word: word_display.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::MixedDigit,
                    start,
                    end,
                    auto_suggestion: None,
                    editor_clean: editor_clean(),
                });
                continue;
            }

            if opts.include_unknown_words
                && let Some(d) = dict
            {
                if word_display.len() < 2 || is_roman_numeral(word_display) {
                    continue;
                }
                if has_digit && !has_hyphen {
                    continue;
                }
                if !check_with_dictionary_memo(d, word_display, dict_memo) {
                    hits.push(Hit {
                        key: key_str.to_string(),
                        word: word_display.to_string(),
                        category: WordReviewCategory::UnknownWord,
                        reason: WordReviewReason::UnknownWord,
                        start,
                        end,
                        auto_suggestion: None,
                        editor_clean: editor_clean(),
                    });
                }
            }
            continue;
        }

        // Full Unicode path (accented letters, curly apostrophes, soft hyphens, non-Latin scripts).
        let clean_nfc: String = word_display.nfc().filter(|&c| c != '\u{00AD}').collect();
        let key = canonical_bounded_key(&clean_nfc);
        if accepted_keys.contains(&key) {
            continue;
        }
        let editor_clean = || {
            trimmed.len() == word_display.len()
                && !trimmed.contains('\u{00AD}')
                && on_editor_word_edges(text, start, end)
        };

        // Source/ebook markers (`etext`, `pgdp`, `gutenberg`, etc.)
        if opts.include_source_markers && is_source_marker_word(&key) {
            hits.push(Hit {
                key,
                word: word_display.to_string(),
                category: WordReviewCategory::Artifact,
                reason: WordReviewReason::SourceMarker,
                start,
                end,
                auto_suggestion: None,
                editor_clean: editor_clean(),
            });
            continue;
        }

        // Mixed-digit OCR artifacts (`1t`, `l0ve`, `0f`, `l0ve-story`), excluding `21st-century`.
        let has_digit = clean_nfc.bytes().any(|b| b.is_ascii_digit());
        if has_digit && opts.include_artifacts && is_mixed_digit_artifact(&clean_nfc) {
            hits.push(Hit {
                key,
                word: word_display.to_string(),
                category: WordReviewCategory::Artifact,
                reason: WordReviewReason::MixedDigit,
                start,
                end,
                auto_suggestion: None,
                editor_clean: editor_clean(),
            });
            continue;
        }

        // Hunspell unknown words
        if opts.include_unknown_words
            && let Some(d) = dict
        {
            if clean_nfc.chars().count() < 2 || is_roman_numeral(&clean_nfc) {
                continue;
            }
            if has_digit && !clean_nfc.contains('-') {
                // Allowlisted numeric codes (`20mm`, `1st`, `A4`, `21st-century`).
                continue;
            }
            if !check_with_dictionary_memo(d, &clean_nfc, dict_memo) {
                hits.push(Hit {
                    key,
                    word: word_display.to_string(),
                    category: WordReviewCategory::UnknownWord,
                    reason: WordReviewReason::UnknownWord,
                    start,
                    end,
                    auto_suggestion: None,
                    editor_clean: editor_clean(),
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

/// Mirrors `edit::finder::is_word_char` / `on_word_edges` / `search_lowercase` to verify that
/// every occurrence in a group is matched identically by literal whole-word `ReplaceText`.
fn is_editor_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn on_editor_word_edges(seg: &str, start: usize, end: usize) -> bool {
    let slice = &seg[start..end];
    let (Some(first), Some(last)) = (slice.chars().next(), slice.chars().next_back()) else {
        return false;
    };
    let before = seg[..start].chars().next_back();
    let after = seg[end..].chars().next();
    let joins = |edge: char, next: Option<char>| {
        is_editor_word_char(edge) && next.is_some_and(is_editor_word_char)
    };
    !joins(first, before) && !joins(last, after)
}

fn editor_search_lowercase(ch: char) -> std::char::ToLowercase {
    let ch = if ch == 'ς' { 'σ' } else { ch };
    ch.to_lowercase()
}

fn is_all_caps_word(s: &str) -> bool {
    let mut has_alpha = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            has_alpha = true;
            if !c.is_uppercase() {
                return false;
            }
        }
    }
    has_alpha
}

fn starts_uppercase(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(char::is_uppercase)
}

#[derive(Clone, Copy)]
struct CachedHit {
    node_id: NodeId,
    block_index: Option<usize>,
    seg_slot: usize,
    start: usize,
    end: usize,
    order_pos: usize,
}

struct CachedGroup {
    key: String,
    word: String,
    reason: WordReviewReason,
    category: WordReviewCategory,
    all_capitalized: bool,
    variants: HashMap<String, usize>,
    hits: Vec<CachedHit>,
    auto_suggestion: Option<String>,
    all_hits_editor_clean: bool,
    shared_caption_assets: Vec<AssetId>,
    acceptable: bool,
}

#[derive(Debug, Clone)]
struct CachedGroupDetail {
    suggestions: Vec<String>,
    whole_word_replaceable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WordReviewCacheKey {
    state_version: u64,
    dict_sha256: Option<String>,
    dedup_scope: Option<Vec<NodeId>>,
    scan_opts: SegmentScanOptions,
}

struct CachedWordReviewSnapshot {
    key: WordReviewCacheKey,
    total_words_scanned: usize,
    skipped_code_blocks: usize,
    total_occurrences: usize,
    artifact_groups: usize,
    reviewed_node_ids: HashSet<NodeId>,
    groups: Vec<CachedGroup>,
    group_index: HashMap<(WordReviewReason, String), usize>,
    unreviewed_shared_caption_assets: Option<HashSet<AssetId>>,
    details: HashMap<usize, CachedGroupDetail>,
}

/// Session-resident bounded cache for Review Words scanning and dictionary lookups.
///
/// Retains:
/// - `dict_memo`: bounded `(dict_sha256, HashMap<String, bool>)` of pure `check_with_dictionary`
///   results (at most `MAX_DICT_MEMO_ENTRIES`) so repeated scans and post-edit re-scans skip
///   redundant Hunspell lookups.
/// - `snapshot`: at most one exact `state_version`-keyed `CachedWordReviewSnapshot` (skipped if
///   total hits exceed `MAX_CACHED_SNAPSHOT_HITS`) so reopening, pagination, filtering, and
///   `list_word_occurrences` complete without rescanning the manuscript.
#[derive(Default)]
pub(crate) struct WordReviewCache {
    dict_memo_sha256: Option<String>,
    dict_memo: HashMap<String, bool>,
    snapshot: Option<CachedWordReviewSnapshot>,
}

impl WordReviewCache {
    pub(crate) fn clear_all(&mut self) {
        self.dict_memo_sha256 = None;
        self.dict_memo.clear();
        self.snapshot = None;
    }

    pub(crate) fn clear_snapshot(&mut self) {
        self.snapshot = None;
    }

    #[cfg(test)]
    pub(crate) fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(crate) fn on_dictionary_changed(&mut self, next_sha256: Option<&str>) {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.key.dict_sha256.as_deref() != next_sha256)
        {
            self.snapshot = None;
        }
        if self.dict_memo_sha256.as_deref() != next_sha256 {
            self.dict_memo_sha256 = next_sha256.map(str::to_string);
            self.dict_memo.clear();
        }
    }

    /// Updates an exact-version cached snapshot in-place when `accept_words` adds spellings that
    /// cannot alter broken-hyphen masks (`"- "`), avoiding a full-manuscript rescan on repeated
    /// "Allow in book" clicks while preserving bit-for-bit parity with a fresh scan.
    pub(crate) fn on_words_accepted(
        &mut self,
        prev_state_version: u64,
        next_state_version: u64,
        added_keys: &HashSet<String>,
    ) {
        let Some(snap) = self.snapshot.as_mut() else {
            return;
        };
        if snap.key.state_version != prev_state_version
            || added_keys.iter().any(|k| k.contains("- "))
        {
            self.snapshot = None;
            return;
        }
        snap.key.state_version = next_state_version;
        let old_groups = std::mem::take(&mut snap.groups);
        let old_details = std::mem::take(&mut snap.details);
        let mut new_groups = Vec::with_capacity(old_groups.len());
        let mut new_index = HashMap::with_capacity(old_groups.len());
        let mut new_details = HashMap::with_capacity(old_details.len());
        let mut total_occurrences = 0usize;
        let mut artifact_groups = 0usize;
        for (old_idx, group) in old_groups.into_iter().enumerate() {
            if added_keys.contains(&group.key) {
                continue;
            }
            let new_idx = new_groups.len();
            total_occurrences += group.hits.len();
            if group.category == WordReviewCategory::Artifact {
                artifact_groups += 1;
            }
            new_index.insert((group.reason, group.key.clone()), new_idx);
            if let Some(detail) = old_details.get(&old_idx) {
                new_details.insert(new_idx, detail.clone());
            }
            new_groups.push(group);
        }
        snap.groups = new_groups;
        snap.group_index = new_index;
        snap.details = new_details;
        snap.total_occurrences = total_occurrences;
        snap.artifact_groups = artifact_groups;
    }

    fn sync_dict_memo(&mut self, dict_sha256: Option<&str>) -> &mut HashMap<String, bool> {
        if self.dict_memo_sha256.as_deref() != dict_sha256 {
            self.dict_memo_sha256 = dict_sha256.map(str::to_string);
            self.dict_memo.clear();
        }
        &mut self.dict_memo
    }
}

struct GroupAccum {
    key: String,
    reason: WordReviewReason,
    category: WordReviewCategory,
    all_capitalized: bool,
    variants: HashMap<String, usize>,
    hits: Vec<CachedHit>,
    auto_suggestion: Option<String>,
    all_hits_editor_clean: bool,
    shared_caption_assets: Vec<AssetId>,
}

impl GroupAccum {
    /// Picks a deterministic, encounter-order-independent display spelling:
    /// prefers mixed/lowercase over ALL-CAPS (when any non-all-caps form appeared),
    /// then prefers lowercase over capitalized, then highest frequency, then lexicographic order.
    fn pick_display_word(&self) -> String {
        let mut best: Option<(&str, usize, bool, bool)> = None;
        for (variant, &count) in &self.variants {
            let all_caps = is_all_caps_word(variant);
            let cap = starts_uppercase(variant);
            let better = match best {
                None => true,
                Some((b_var, b_cnt, b_all_caps, b_cap)) => {
                    (all_caps, cap, usize::MAX - count, variant.as_str())
                        < (b_all_caps, b_cap, usize::MAX - b_cnt, b_var)
                }
            };
            if better {
                best = Some((variant.as_str(), count, all_caps, cap));
            }
        }
        best.map(|(v, _, _, _)| v.to_string())
            .unwrap_or_else(|| self.key.clone())
    }
}

fn normalize_group_hit_order(hits: &mut [CachedHit]) {
    let mut start = 0;
    while start < hits.len() {
        let key = (hits[start].node_id, hits[start].block_index);
        let mut end = start + 1;
        let mut out_of_order = false;
        while end < hits.len() && (hits[end].node_id, hits[end].block_index) == key {
            if hits[end].order_pos < hits[end - 1].order_pos {
                out_of_order = true;
            }
            end += 1;
        }
        if out_of_order {
            hits[start..end].sort_by_key(|h| (h.order_pos, h.start, h.end));
        }
        start = end;
    }
}

/// Checks whether any `Block::Preformatted` inside the caller's scope contains a whole-word
/// case-insensitive match for `needle`, ensuring `whole_word_replaceable` never silently targets
/// code blocks that Review Words intentionally skipped.
fn text_has_editor_whole_word_match(haystack: &str, needle_folded: &[char]) -> bool {
    if needle_folded.is_empty() || haystack.is_empty() {
        return false;
    }
    let chars: Vec<char> = haystack.chars().collect();
    let mut folded: Vec<char> = Vec::with_capacity(chars.len());
    let mut orig_idx: Vec<usize> = Vec::with_capacity(chars.len());
    let mut is_start: Vec<bool> = Vec::with_capacity(chars.len());
    for (ci, &ch) in chars.iter().enumerate() {
        for (j, fc) in editor_search_lowercase(ch).enumerate() {
            folded.push(fc);
            orig_idx.push(ci);
            is_start.push(j == 0);
        }
    }
    if folded.len() < needle_folded.len() {
        return false;
    }
    let nlen = needle_folded.len();
    for i in 0..=folded.len() - nlen {
        if !is_start[i] {
            continue;
        }
        if i + nlen < folded.len() && !is_start[i + nlen] {
            continue;
        }
        if &folded[i..i + nlen] == needle_folded {
            let start_c = orig_idx[i];
            let end_c = orig_idx[i + nlen - 1] + 1;
            let before = start_c.checked_sub(1).map(|k| chars[k]);
            let after = chars.get(end_c).copied();
            let first = chars[start_c];
            let last = chars[end_c - 1];
            let joins = |edge: char, next: Option<char>| {
                is_editor_word_char(edge) && next.is_some_and(is_editor_word_char)
            };
            if !joins(first, before) && !joins(last, after) {
                return true;
            }
        }
    }
    false
}

fn preformatted_blocks_match(
    work: &Work,
    scope_node_ids: Option<&[NodeId]>,
    needle_folded: &[char],
) -> bool {
    let allow: Option<HashSet<NodeId>> = nodes_in_scope(work, scope_node_ids, false)
        .ok()
        .flatten()
        .map(|ids| ids.into_iter().collect());
    fn walk_blocks(blocks: &[Block], needle_folded: &[char]) -> bool {
        for block in blocks {
            match block {
                Block::Preformatted { content, .. } => {
                    let mut cursor = 0usize;
                    let (host, notes) = extract_prose_ordered(content, &mut cursor);
                    if text_has_editor_whole_word_match(&host.text, needle_folded)
                        || notes
                            .iter()
                            .any(|n| text_has_editor_whole_word_match(&n.text, needle_folded))
                    {
                        return true;
                    }
                }
                Block::BlockQuote(inner) if walk_blocks(inner, needle_folded) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
    fn walk_nodes(
        nodes: &[LiteraryNode],
        allow: Option<&HashSet<NodeId>>,
        needle: &[char],
    ) -> bool {
        for node in nodes {
            if allow.is_none_or(|set| set.contains(&node.id)) && walk_blocks(&node.blocks, needle) {
                return true;
            }
            if walk_nodes(&node.children, allow, needle) {
                return true;
            }
        }
        false
    }
    walk_nodes(&work.tree, allow.as_ref(), needle_folded)
}

/// Rolls up leaf hit counts per node through the tree's ancestor containers so they match
/// `ReplaceReport::by_node` identically (every node with non-zero own or descendant matches).
fn expected_node_match_counts(
    nodes: &[LiteraryNode],
    own_counts: &HashMap<NodeId, usize>,
    out: &mut HashMap<NodeId, usize>,
) -> usize {
    let mut sum = 0;
    for node in nodes {
        let own = own_counts.get(&node.id).copied().unwrap_or(0);
        let child_sum = expected_node_match_counts(&node.children, own_counts, out);
        let total = own + child_sum;
        if total > 0 {
            out.insert(node.id, total);
        }
        sum += total;
    }
    sum
}

/// Collects every `AssetId` that has an active shared `caption_override` placement inside a node
/// that `ReplaceText` over `scope_node_ids` would touch, but that `review_words` did NOT review
/// (for example, an excluded chapter inside an unscoped review, an explicit multi-node scope
/// `[A, B]`, or a parent container `[Part I]`).
///
/// Computed once per `review_words` call in O(N) so `is_exact_whole_word_replaceable` checks each
/// hit in O(1) without rescanning the tree.
fn collect_unreviewed_shared_caption_assets(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    scope_node_ids: Option<&[NodeId]>,
    reviewed_node_ids: &HashSet<NodeId>,
) -> HashSet<AssetId> {
    let mut out = HashSet::new();
    if !image_overrides
        .values()
        .any(|s| s.placement != ImagePlacement::Hidden && s.caption_override.is_some())
    {
        return out;
    }
    let editor_scope: Option<HashSet<NodeId>> = nodes_in_scope(work, scope_node_ids, false)
        .ok()
        .flatten()
        .map(|ids| ids.into_iter().collect());
    let empty_handled: HashSet<AssetId> = HashSet::new();
    let mut path = Vec::with_capacity(4);

    fn walk_blocks(
        node_id: NodeId,
        blocks: &[Block],
        path: &mut Vec<usize>,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        empty_handled: &HashSet<AssetId>,
        out: &mut HashSet<AssetId>,
    ) {
        for (i, block) in blocks.iter().enumerate() {
            match block {
                Block::Image {
                    asset_id, caption, ..
                } => {
                    path.push(i);
                    let occ_key = ImageSpec::occurrence_key_path(node_id, path);
                    if matches!(
                        active_image_caption(
                            asset_id,
                            &occ_key,
                            caption.as_deref(),
                            image_overrides,
                            empty_handled,
                        ),
                        ActiveImageCaption::Override(_)
                    ) {
                        out.insert(asset_id.clone());
                    }
                    path.pop();
                }
                Block::BlockQuote(inner) => {
                    path.push(i);
                    walk_blocks(node_id, inner, path, image_overrides, empty_handled, out);
                    path.pop();
                }
                _ => {}
            }
        }
    }

    for node in work.reading_order_nodes() {
        let in_editor_scope = editor_scope
            .as_ref()
            .is_none_or(|set| set.contains(&node.id));
        if in_editor_scope && !reviewed_node_ids.contains(&node.id) {
            path.clear();
            walk_blocks(
                node.id,
                &node.blocks,
                &mut path,
                image_overrides,
                &empty_handled,
                &mut out,
            );
        }
    }
    out
}

/// Verifies whether `ReplaceText` with `whole_word: true, case_sensitive: false, include_titles: true`
/// over the caller's exact `scope_node_ids` matches this group's exact occurrences (same total,
/// same chapters/nodes, zero preformatted matches, zero unreviewed shared-caption placements)
/// and nothing else.
#[allow(clippy::too_many_arguments)]
fn is_exact_whole_word_replaceable(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    scope_node_ids: Option<&[NodeId]>,
    unreviewed_shared_caption_assets: &HashSet<AssetId>,
    skipped_code_blocks: usize,
    group: &CachedGroup,
) -> bool {
    let display_word = group.word.as_str();
    if display_word.is_empty()
        || is_url_token(display_word)
        || display_word.contains('\u{00AD}')
        || !group.all_hits_editor_clean
    {
        return false;
    }
    // When `ReplaceText` over `scope_node_ids` would modify a shared `caption_override` that
    // also belongs to an unreviewed/excluded chapter in editor scope, refuse to certify
    // whole-word replacement in O(1).
    if group
        .shared_caption_assets
        .iter()
        .any(|aid| unreviewed_shared_caption_assets.contains(aid))
    {
        return false;
    }
    // Every variant in this group must match `display_word` under literal case-insensitive search
    // (rejecting NFD vs NFC, soft hyphens, mixed straight/curly `'`).
    let display_folded: Vec<char> = display_word
        .chars()
        .flat_map(editor_search_lowercase)
        .collect();
    if !group.variants.keys().all(|variant| {
        variant
            .chars()
            .flat_map(editor_search_lowercase)
            .eq(display_folded.iter().copied())
    }) {
        return false;
    }
    // Never certify whole-word replacement when any skipped preformatted code block in scope matches.
    if skipped_code_blocks > 0 && preformatted_blocks_match(work, scope_node_ids, &display_folded) {
        return false;
    }
    let search_opts = ReplaceOptions {
        case_sensitive: false,
        whole_word: true,
        regex: false,
        include_titles: true,
        samples: SampleWindow {
            limit: 0,
            ..Default::default()
        },
        caption_placements: false,
        own_only: false,
        skip: None,
        only: None,
    };
    let Ok(rep) = search_text(
        work,
        image_overrides,
        scope_node_ids,
        display_word,
        &search_opts,
    ) else {
        return false;
    };
    if rep.matches != group.hits.len() {
        return false;
    }
    let mut own_counts: HashMap<NodeId, usize> = HashMap::new();
    for hit in &group.hits {
        *own_counts.entry(hit.node_id).or_insert(0) += 1;
    }
    let mut expected_by_node: HashMap<NodeId, usize> = HashMap::new();
    expected_node_match_counts(&work.tree, &own_counts, &mut expected_by_node);
    rep.by_node.len() == expected_by_node.len()
        && rep
            .by_node
            .iter()
            .all(|nc| expected_by_node.get(&nc.node_id) == Some(&nc.count))
}

fn canonical_scope_ids(scope_node_ids: Option<&[NodeId]>) -> Option<Vec<NodeId>> {
    let ids = scope_node_ids?;
    let mut out: Vec<NodeId> = ids.to_vec();
    out.sort_unstable();
    out.dedup();
    Some(out)
}

impl CachedWordReviewSnapshot {
    fn ensure_group_detail(
        &mut self,
        group_idx: usize,
        work: &Work,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        dict: Option<&LoadedDictionary>,
    ) -> CachedGroupDetail {
        if let Some(cached) = self.details.get(&group_idx) {
            return cached.clone();
        }
        let unreviewed = self
            .unreviewed_shared_caption_assets
            .get_or_insert_with(|| {
                collect_unreviewed_shared_caption_assets(
                    work,
                    image_overrides,
                    self.key.dedup_scope.as_deref(),
                    &self.reviewed_node_ids,
                )
            });
        let group = &self.groups[group_idx];
        let whole_word_replaceable = is_exact_whole_word_replaceable(
            work,
            image_overrides,
            self.key.dedup_scope.as_deref(),
            unreviewed,
            self.skipped_code_blocks,
            group,
        );
        let mut suggestions = Vec::new();
        if let Some(ref auto) = group.auto_suggestion {
            suggestions.push(auto.clone());
        } else if group.reason == WordReviewReason::UnknownWord
            && let Some(d) = dict
        {
            suggestions = d.suggest(&group.word, 5);
        }
        let detail = CachedGroupDetail {
            suggestions,
            whole_word_replaceable,
        };
        self.details.insert(group_idx, detail.clone());
        detail
    }
}

#[allow(clippy::too_many_arguments)]
fn build_word_review_snapshot(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    dict_memo: &mut HashMap<String, bool>,
    cache_key: WordReviewCacheKey,
) -> Result<CachedWordReviewSnapshot, SessionError> {
    let scoped_nodes = collect_scoped_nodes(
        work,
        cache_key.dedup_scope.as_deref(),
        excluded_node_ids,
        printed_node_ids,
    )?;
    let accepted_keys = build_accepted_key_set(accepted_words);
    let scan_opts = cache_key.scan_opts;

    let mut total_words_scanned = 0usize;
    let mut skipped_code_blocks = 0usize;
    let mut groups: HashMap<(WordReviewReason, String), GroupAccum> = HashMap::new();
    let mut reviewed_node_ids = HashSet::with_capacity(scoped_nodes.len());
    let mut handled_overrides: HashSet<AssetId> = HashSet::new();
    let mut path = Vec::with_capacity(4);
    let mut raw_words: Vec<(usize, usize)> = Vec::with_capacity(128);

    let mut record_hits = |node_id: NodeId,
                           block_index: Option<usize>,
                           seg_slot: usize,
                           text: &str,
                           base_order: usize,
                           jumps: &[(usize, usize)],
                           shared_caption_asset: Option<&AssetId>| {
        let hits = scan_segment(
            text,
            dict,
            dict_memo,
            &accepted_keys,
            scan_opts,
            &mut raw_words,
            &mut total_words_scanned,
        );
        for hit in hits {
            let gkey = (hit.reason, hit.key.clone());
            let loc = CachedHit {
                node_id,
                block_index,
                seg_slot,
                start: hit.start,
                end: hit.end,
                order_pos: order_pos_at(base_order, jumps, hit.start),
            };
            match groups.get_mut(&gkey) {
                Some(acc) => {
                    acc.hits.push(loc);
                    if !starts_uppercase(&hit.word) {
                        acc.all_capitalized = false;
                    }
                    if !hit.editor_clean {
                        acc.all_hits_editor_clean = false;
                    }
                    if let Some(aid) = shared_caption_asset
                        && !acc.shared_caption_assets.contains(aid)
                    {
                        acc.shared_caption_assets.push(aid.clone());
                    }
                    *acc.variants.entry(hit.word).or_insert(0) += 1;
                    if acc.auto_suggestion.is_none() {
                        acc.auto_suggestion = hit.auto_suggestion;
                    }
                }
                None => {
                    let mut variants = HashMap::with_capacity(2);
                    let cap = starts_uppercase(&hit.word);
                    variants.insert(hit.word, 1);
                    let shared_caption_assets = shared_caption_asset
                        .map(|aid| vec![aid.clone()])
                        .unwrap_or_default();
                    groups.insert(
                        gkey,
                        GroupAccum {
                            key: hit.key,
                            reason: hit.reason,
                            category: hit.category,
                            all_capitalized: cap,
                            variants,
                            hits: vec![loc],
                            auto_suggestion: hit.auto_suggestion,
                            all_hits_editor_clean: hit.editor_clean,
                            shared_caption_assets,
                        },
                    );
                }
            }
        }
    };

    for node in scoped_nodes {
        reviewed_node_ids.insert(node.id);
        if !node.title.trim().is_empty() {
            record_hits(node.id, None, 0, &node.title, 0, &[], None);
        }
        for (bidx, block) in node.blocks.iter().enumerate() {
            if masked_paired_image_at(node.id, &[], &node.blocks, bidx, image_overrides).is_some() {
                continue;
            }
            path.clear();
            path.push(bidx);
            let mut seg_slot = 0usize;
            let mut order_cursor = 0usize;
            visit_block_prose(
                node.id,
                block,
                &mut path,
                image_overrides,
                &mut handled_overrides,
                &mut seg_slot,
                &mut order_cursor,
                &mut skipped_code_blocks,
                &mut |slot, text, base_order, jumps, shared_asset| {
                    record_hits(
                        node.id,
                        Some(bidx),
                        slot,
                        text,
                        base_order,
                        jumps,
                        shared_asset,
                    );
                },
            );
        }
    }

    let mut all_groups: Vec<CachedGroup> = groups
        .into_values()
        .map(|mut acc| {
            normalize_group_hit_order(&mut acc.hits);
            let word = acc.pick_display_word();
            let auto_suggestion = if acc.reason == WordReviewReason::BrokenHyphen {
                word.split_once("- ")
                    .and_then(|(left, right)| {
                        broken_hyphen_suggestion(left, right, dict, dict_memo)
                    })
                    .or(acc.auto_suggestion)
            } else {
                acc.auto_suggestion
            };
            let acceptable = normalize_accepted_word(&word).is_ok();
            CachedGroup {
                key: acc.key,
                word,
                reason: acc.reason,
                category: acc.category,
                all_capitalized: acc.all_capitalized,
                variants: acc.variants,
                hits: acc.hits,
                auto_suggestion,
                all_hits_editor_clean: acc.all_hits_editor_clean,
                shared_caption_assets: acc.shared_caption_assets,
                acceptable,
            }
        })
        .collect();

    // High-signal ranking:
    // 0: OCR scan artifacts (MixedDigit, BrokenHyphen)
    // 1: Source / ebook markers (`etext`, `pgdp`, URLs)
    // 2: Low-frequency lowercase unknown words (count <= 3, ascending count -> likely typos)
    // 3: Higher-frequency lowercase unknown words (descending count -> archaic forms to accept once)
    // 4: Capitalized / ALL-CAPS unknown words (descending count -> character names to accept once)
    all_groups.sort_by(|a, b| {
        let rank = |g: &CachedGroup| -> (u8, usize) {
            let count = g.hits.len();
            match g.reason {
                WordReviewReason::MixedDigit | WordReviewReason::BrokenHyphen => {
                    (0, usize::MAX - count)
                }
                WordReviewReason::SourceMarker => (1, usize::MAX - count),
                WordReviewReason::UnknownWord if !g.all_capitalized && count <= 3 => (2, count),
                WordReviewReason::UnknownWord if !g.all_capitalized => (3, usize::MAX - count),
                WordReviewReason::UnknownWord => (4, usize::MAX - count),
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.key.cmp(&b.key))
    });

    let total_occurrences: usize = all_groups.iter().map(|g| g.hits.len()).sum();
    let artifact_groups = all_groups
        .iter()
        .filter(|g| g.category == WordReviewCategory::Artifact)
        .count();
    let mut group_index = HashMap::with_capacity(all_groups.len());
    for (idx, g) in all_groups.iter().enumerate() {
        group_index.insert((g.reason, g.key.clone()), idx);
    }

    Ok(CachedWordReviewSnapshot {
        key: cache_key,
        total_words_scanned,
        skipped_code_blocks,
        total_occurrences,
        artifact_groups,
        reviewed_node_ids,
        groups: all_groups,
        group_index,
        unreviewed_shared_caption_assets: None,
        details: HashMap::new(),
    })
}

/// Ensures `cache` holds a snapshot matching `cache_key`, building one if needed. Returns a
/// mutable borrow of the snapshot (either stored inside `cache` when within `MAX_CACHED_SNAPSHOT_HITS`,
/// or inside `ephemeral_slot` for pathologically huge hit sets so session memory stays bounded).
#[allow(clippy::too_many_arguments)]
fn with_word_review_snapshot<'a>(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    cache_key: WordReviewCacheKey,
    cache: &'a mut WordReviewCache,
    ephemeral_slot: &'a mut Option<CachedWordReviewSnapshot>,
) -> Result<&'a mut CachedWordReviewSnapshot, SessionError> {
    let hit = cache
        .snapshot
        .as_ref()
        .is_some_and(|snap| snap.key == cache_key);
    if hit {
        return Ok(cache.snapshot.as_mut().expect("checked snapshot hit"));
    }
    let dict_sha = cache_key.dict_sha256.clone();
    let dict_memo = cache.sync_dict_memo(dict_sha.as_deref());
    let snap = build_word_review_snapshot(
        work,
        image_overrides,
        excluded_node_ids,
        printed_node_ids,
        accepted_words,
        dict,
        dict_memo,
        cache_key,
    )?;
    if snap.total_occurrences <= MAX_CACHED_SNAPSHOT_HITS {
        cache.snapshot = Some(snap);
        Ok(cache.snapshot.as_mut().expect("stored snapshot"))
    } else {
        cache.snapshot = None;
        *ephemeral_slot = Some(snap);
        Ok(ephemeral_slot.as_mut().expect("ephemeral snapshot"))
    }
}

fn collect_scoped_nodes<'a>(
    work: &'a Work,
    scope_node_ids: Option<&[NodeId]>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
) -> Result<Vec<&'a LiteraryNode>, SessionError> {
    let expanded =
        nodes_in_scope(work, scope_node_ids, false).map_err(SessionError::InvalidInput)?;
    let allow_set: Option<HashSet<NodeId>> =
        expanded.as_ref().map(|ids| ids.iter().copied().collect());
    // When reviewing the whole book (`scope_node_ids: None`), follow the printed book's active
    // node list (omitting both deliberate exclusions and auto-excluded boilerplate such as
    // Gutenberg license pages). When targeting a multi-node scope, skip deliberate exclusions.
    // When targeting one specific chapter explicitly, let the binder inspect it.
    let unscoped = expanded.is_none();
    let skip_excluded = match &expanded {
        None => true,
        Some(ids) => ids.len() > 1,
    };
    fn walk<'a>(
        nodes: &'a [LiteraryNode],
        allow: Option<&HashSet<NodeId>>,
        excluded: &BTreeSet<NodeId>,
        printed: &BTreeSet<NodeId>,
        unscoped: bool,
        skip_excluded: bool,
        out: &mut Vec<&'a LiteraryNode>,
    ) {
        for node in nodes {
            let in_scope = if unscoped {
                printed.is_empty() || printed.contains(&node.id)
            } else {
                allow.is_none_or(|set| set.contains(&node.id))
            };
            let is_excluded = skip_excluded && excluded.contains(&node.id);
            if in_scope && !is_excluded {
                out.push(node);
            }
            if !node.children.is_empty() {
                walk(
                    &node.children,
                    allow,
                    excluded,
                    printed,
                    unscoped,
                    skip_excluded,
                    out,
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &work.tree,
        allow_set.as_ref(),
        excluded_node_ids,
        printed_node_ids,
        unscoped,
        skip_excluded,
        &mut out,
    );
    Ok(out)
}

/// Scans included prose in `scope_node_ids` (or the whole work) using `cache` and returns a
/// bounded, prioritized, paginated [`WordReviewReport`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn review_words_cached(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    book_language: Option<String>,
    state_version: u64,
    options: &WordReviewOptions,
    cache: &mut WordReviewCache,
) -> Result<WordReviewReport, SessionError> {
    super::dict::validate_word_filter(options.filter.as_deref())?;
    let dedup_scope = canonical_scope_ids(options.scope_node_ids.as_deref());
    let scan_opts = SegmentScanOptions {
        include_artifacts: options.include_artifacts,
        include_source_markers: options.include_source_markers,
        include_unknown_words: options.include_unknown_words,
    };
    let cache_key = WordReviewCacheKey {
        state_version,
        dict_sha256: dict.map(|d| d.info.sha256.clone()),
        dedup_scope,
        scan_opts,
    };

    let mut ephemeral = None;
    let snap = with_word_review_snapshot(
        work,
        image_overrides,
        excluded_node_ids,
        printed_node_ids,
        accepted_words,
        dict,
        cache_key,
        cache,
        &mut ephemeral,
    )?;

    let filter_lower = options
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(canonical_bounded_key);

    let (total_groups, total_occurrences, artifact_groups, page_indices): (
        usize,
        usize,
        usize,
        Vec<usize>,
    ) = if let Some(ref q) = filter_lower {
        let matched: Vec<usize> = snap
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                g.key.contains(q.as_str())
                    || g.variants
                        .keys()
                        .any(|v| canonical_bounded_key(v).contains(q.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
        let total_groups = matched.len();
        let total_occurrences: usize = matched.iter().map(|&i| snap.groups[i].hits.len()).sum();
        let artifact_groups = matched
            .iter()
            .filter(|&&i| snap.groups[i].category == WordReviewCategory::Artifact)
            .count();
        let limit = options.limit.clamp(1, MAX_WORD_REVIEW_GROUPS_PAGE);
        let offset = options.offset.min(total_groups);
        let end = (offset + limit).min(total_groups);
        (
            total_groups,
            total_occurrences,
            artifact_groups,
            matched[offset..end].to_vec(),
        )
    } else {
        let total_groups = snap.groups.len();
        let limit = options.limit.clamp(1, MAX_WORD_REVIEW_GROUPS_PAGE);
        let offset = options.offset.min(total_groups);
        let end = (offset + limit).min(total_groups);
        (
            total_groups,
            snap.total_occurrences,
            snap.artifact_groups,
            (offset..end).collect(),
        )
    };

    let unknown_groups = total_groups.saturating_sub(artifact_groups);
    let limit = options.limit.clamp(1, MAX_WORD_REVIEW_GROUPS_PAGE);
    let offset = options.offset.min(total_groups);
    let has_more = offset + page_indices.len() < total_groups;

    // Resolve only the distinct nodes needed for the visible page's sample snippets.
    let needed_nodes: HashSet<NodeId> = page_indices
        .iter()
        .map(|&gi| snap.groups[gi].hits[0].node_id)
        .collect();
    let node_map = resolve_nodes_by_id(work, &needed_nodes);

    let mut page_groups = Vec::with_capacity(page_indices.len());
    for gidx in page_indices {
        let (suggestions, whole_word_replaceable) = if options.defer_group_details {
            let g = &snap.groups[gidx];
            (g.auto_suggestion.iter().cloned().collect(), false)
        } else {
            let detail = snap.ensure_group_detail(gidx, work, image_overrides, dict);
            (detail.suggestions, detail.whole_word_replaceable)
        };
        let g = &snap.groups[gidx];
        let first = g.hits[0];
        let (chapter_title, before, matched, after) = match node_map.get(&first.node_id) {
            Some(node) => {
                let (b, m, a) = snippet_for_hit(node, image_overrides, first);
                (counted_title(&node.title, MAX_COUNTED_TITLE_BYTES), b, m, a)
            }
            None => (String::new(), String::new(), g.word.clone(), String::new()),
        };
        let sample = WordReviewSample {
            node_id: first.node_id,
            chapter_title,
            block_index: first.block_index,
            before,
            matched,
            after,
        };
        page_groups.push(WordReviewGroup {
            key: g.key.clone(),
            word: g.word.clone(),
            category: g.category,
            reason: g.reason,
            count: g.hits.len(),
            suggestions,
            sample,
            whole_word_replaceable,
            acceptable: g.acceptable,
        });
    }

    Ok(WordReviewReport {
        state_version,
        book_language,
        dictionary_id: dict.map(|d| d.info.id.clone()),
        dictionary_name: dict.map(|d| d.info.name.clone()),
        dictionary_language: dict.and_then(|d| d.info.language.clone()),
        total_words_scanned: snap.total_words_scanned,
        total_groups,
        total_occurrences,
        artifact_groups,
        unknown_groups,
        accepted_count: accepted_words.len(),
        skipped_code_blocks: snap.skipped_code_blocks,
        groups: page_groups,
        offset,
        limit,
        has_more,
    })
}

/// Scans included prose in `scope_node_ids` (or the whole work) and returns a bounded,
/// prioritized, paginated [`WordReviewReport`].
#[allow(clippy::too_many_arguments)]
pub fn review_words(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    book_language: Option<String>,
    state_version: u64,
    options: &WordReviewOptions,
) -> Result<WordReviewReport, SessionError> {
    let mut local_cache = WordReviewCache::default();
    review_words_cached(
        work,
        image_overrides,
        excluded_node_ids,
        printed_node_ids,
        accepted_words,
        dict,
        book_language,
        state_version,
        options,
        &mut local_cache,
    )
}

/// Lists paginated occurrences of one specific flagged group key/reason inside `scope_node_ids`,
/// reusing `cache` and resolving exact `suggestions`, `whole_word_replaceable`, and
/// `change_ordinal` for inline replacement.
#[allow(clippy::too_many_arguments)]
pub(crate) fn list_word_occurrences_cached(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    state_version: u64,
    scope_node_ids: Option<&[NodeId]>,
    key: &str,
    reason: WordReviewReason,
    scan_opts: SegmentScanOptions,
    offset: usize,
    limit: usize,
    cache: &mut WordReviewCache,
) -> Result<WordOccurrencesReport, SessionError> {
    let want_key = canonical_bounded_key(key);
    let dedup_scope = canonical_scope_ids(scope_node_ids);
    let cache_key = WordReviewCacheKey {
        state_version,
        dict_sha256: dict.map(|d| d.info.sha256.clone()),
        dedup_scope,
        scan_opts,
    };

    let mut ephemeral = None;
    let snap = with_word_review_snapshot(
        work,
        image_overrides,
        excluded_node_ids,
        printed_node_ids,
        accepted_words,
        dict,
        cache_key,
        cache,
        &mut ephemeral,
    )?;

    let limit = limit.clamp(1, MAX_WORD_OCCURRENCES_PAGE);
    let Some(&gidx) = snap.group_index.get(&(reason, want_key.clone())) else {
        let acceptable = normalize_accepted_word(&want_key).is_ok();
        return Ok(WordOccurrencesReport {
            state_version,
            key: want_key.clone(),
            word: want_key,
            reason,
            suggestions: Vec::new(),
            whole_word_replaceable: false,
            has_shared_caption: false,
            acceptable,
            total: 0,
            offset,
            limit,
            has_more: false,
            items: Vec::new(),
        });
    };

    let detail = snap.ensure_group_detail(gidx, work, image_overrides, dict);
    let group = &snap.groups[gidx];
    let total = group.hits.len();
    let page_start = offset.min(total);
    let page_end = (page_start + limit).min(total);

    // Compute exact per-item `ChangeOccurrence.ordinal` across the prefix up to `page_end`.
    let mut page_ordinals: Vec<Option<usize>> = Vec::with_capacity(page_end - page_start);
    if detail.whole_word_replaceable {
        let mut prev_item: Option<(NodeId, Option<usize>)> = None;
        let mut ord = 0usize;
        for (idx, hit) in group.hits[..page_end].iter().enumerate() {
            let item_key = (hit.node_id, hit.block_index);
            if prev_item == Some(item_key) {
                ord += 1;
            } else {
                prev_item = Some(item_key);
                ord = 0;
            }
            if idx >= page_start {
                page_ordinals.push(Some(ord));
            }
        }
    } else {
        page_ordinals.resize(page_end - page_start, None);
    }

    let needed_nodes: HashSet<NodeId> = group.hits[page_start..page_end]
        .iter()
        .map(|h| h.node_id)
        .collect();
    let node_map = resolve_nodes_by_id(work, &needed_nodes);

    let items = group.hits[page_start..page_end]
        .iter()
        .zip(page_ordinals)
        .map(|(&hit, change_ordinal)| {
            let (chapter_title, before, matched, after) = match node_map.get(&hit.node_id) {
                Some(node) => {
                    let (b, m, a) = snippet_for_hit(node, image_overrides, hit);
                    (counted_title(&node.title, MAX_COUNTED_TITLE_BYTES), b, m, a)
                }
                None => (
                    String::new(),
                    String::new(),
                    group.word.clone(),
                    String::new(),
                ),
            };
            WordOccurrenceItem {
                node_id: hit.node_id,
                chapter_title,
                block_index: hit.block_index,
                change_ordinal,
                before,
                matched,
                after,
            }
        })
        .collect::<Vec<_>>();

    let has_more = page_start + items.len() < total;
    Ok(WordOccurrencesReport {
        state_version,
        key: want_key,
        word: group.word.clone(),
        reason,
        suggestions: detail.suggestions,
        whole_word_replaceable: detail.whole_word_replaceable,
        has_shared_caption: !group.shared_caption_assets.is_empty(),
        acceptable: group.acceptable,
        total,
        offset,
        limit,
        has_more,
        items,
    })
}

/// Lists paginated occurrences of one specific flagged group key/reason inside `scope_node_ids`,
/// sharing the exact same segment extraction, category toggles, and canonical keys as [`review_words`].
#[allow(clippy::too_many_arguments)]
pub fn list_word_occurrences(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
    accepted_words: &BTreeSet<String>,
    dict: Option<&LoadedDictionary>,
    state_version: u64,
    scope_node_ids: Option<&[NodeId]>,
    key: &str,
    reason: WordReviewReason,
    scan_opts: SegmentScanOptions,
    offset: usize,
    limit: usize,
) -> Result<WordOccurrencesReport, SessionError> {
    let mut local_cache = WordReviewCache::default();
    list_word_occurrences_cached(
        work,
        image_overrides,
        excluded_node_ids,
        printed_node_ids,
        accepted_words,
        dict,
        state_version,
        scope_node_ids,
        key,
        reason,
        scan_opts,
        offset,
        limit,
        &mut local_cache,
    )
}

/// Default limit helper for `ListWordOccurrencesArgs`.
pub fn default_word_occurrences_limit() -> usize {
    default_occurrences_limit()
}
