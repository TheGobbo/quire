//! Grouped print-prep word & scan-artifact review across a book's prose.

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

/// Shared category toggles used by both [`review_words`] and [`list_word_occurrences`] so
/// classification and masking never diverge between grouped counts and occurrence listings.
#[derive(Debug, Clone, Copy)]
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
    SOURCE_MARKER_WORDS.contains(&lower)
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

/// Extracts plain prose text from inline AST, keeping ruby `<rb>` base text and separating
/// inline footnotes onto their own segments while leaving a non-word boundary in the host text
/// (matching `edit::run_plan`'s `NOTE_MARK` separation so adjacent tokens never glue together).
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
                // Separate surrounding text without introducing a false `- ` broken-hyphen match.
                if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                    out.push('\u{200B}');
                }
                let mut note = String::new();
                extract_prose_from_inlines(note_inlines, &mut note, footnotes);
                if !note.trim().is_empty() {
                    footnotes.push(note);
                }
            }
        }
    }
}

struct NodeRef<'a> {
    id: NodeId,
    title: &'a str,
}

struct ScopedSegment {
    node_idx: usize,
    block_index: Option<usize>,
    text: String,
    shared_caption_asset: Option<AssetId>,
}

#[allow(clippy::too_many_arguments)]
fn collect_block_prose(
    node_id: NodeId,
    node_idx: usize,
    top_block_index: usize,
    block: &Block,
    path: &mut Vec<usize>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
    out: &mut Vec<ScopedSegment>,
    skipped_code_blocks: &mut usize,
) {
    let mut push_seg = |text: String, shared_caption_asset: Option<AssetId>| {
        if !text.trim().is_empty() {
            out.push(ScopedSegment {
                node_idx,
                block_index: Some(top_block_index),
                text,
                shared_caption_asset,
            });
        }
    };
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            let mut text = String::new();
            let mut notes = Vec::new();
            extract_prose_from_inlines(content, &mut text, &mut notes);
            push_seg(text, None);
            for note in notes {
                push_seg(note, None);
            }
        }
        Block::BlockQuote(inner) => {
            for (ci, child) in inner.iter().enumerate() {
                if masked_paired_image_at(node_id, path, inner, ci, image_overrides).is_some() {
                    continue;
                }
                path.push(ci);
                collect_block_prose(
                    node_id,
                    node_idx,
                    top_block_index,
                    child,
                    path,
                    image_overrides,
                    handled_overrides,
                    out,
                    skipped_code_blocks,
                );
                path.pop();
            }
        }
        Block::List { items, .. } => {
            for item in items {
                let mut text = String::new();
                let mut notes = Vec::new();
                extract_prose_from_inlines(item, &mut text, &mut notes);
                push_seg(text, None);
                for note in notes {
                    push_seg(note, None);
                }
            }
        }
        Block::Table { headers, rows } => {
            for cell in headers.iter().chain(rows.iter().flatten()) {
                let mut text = String::new();
                let mut notes = Vec::new();
                extract_prose_from_inlines(cell, &mut text, &mut notes);
                push_seg(text, None);
                for note in notes {
                    push_seg(note, None);
                }
            }
        }
        Block::Image {
            asset_id, caption, ..
        } => {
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
                    push_seg(text.to_string(), None);
                }
                ActiveImageCaption::Override(text) => {
                    handled_overrides.insert(asset_id.clone());
                    push_seg(text.to_string(), Some(asset_id.clone()));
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

fn collect_scoped_segments<'a>(
    work: &'a Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    scope_node_ids: Option<&[NodeId]>,
    excluded_node_ids: &BTreeSet<NodeId>,
    printed_node_ids: &BTreeSet<NodeId>,
) -> Result<(Vec<NodeRef<'a>>, Vec<ScopedSegment>, usize), SessionError> {
    let scoped_nodes =
        collect_scoped_nodes(work, scope_node_ids, excluded_node_ids, printed_node_ids)?;
    let mut node_refs = Vec::with_capacity(scoped_nodes.len());
    let mut segments = Vec::new();
    let mut skipped_code_blocks = 0usize;
    let mut handled_overrides: HashSet<AssetId> = HashSet::new();
    let mut path = Vec::with_capacity(4);

    for node in scoped_nodes {
        let node_idx = node_refs.len();
        node_refs.push(NodeRef {
            id: node.id,
            title: node.title.as_str(),
        });
        if !node.title.trim().is_empty() {
            segments.push(ScopedSegment {
                node_idx,
                block_index: None,
                text: node.title.clone(),
                shared_caption_asset: None,
            });
        }
        for (bidx, block) in node.blocks.iter().enumerate() {
            if masked_paired_image_at(node.id, &[], &node.blocks, bidx, image_overrides).is_some() {
                continue;
            }
            path.clear();
            path.push(bidx);
            collect_block_prose(
                node.id,
                node_idx,
                bidx,
                block,
                &mut path,
                image_overrides,
                &mut handled_overrides,
                &mut segments,
                &mut skipped_code_blocks,
            );
        }
    }

    Ok((node_refs, segments, skipped_code_blocks))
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
/// and dictionary-unknown words in strictly linear O(N) time.
fn scan_segment(
    text: &str,
    dict: Option<&LoadedDictionary>,
    accepted_keys: &HashSet<String>,
    opts: SegmentScanOptions,
    total_words_scanned: &mut usize,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut url_email_masks: Vec<(usize, usize)> = Vec::new();

    // 1. Detect bare URLs and email addresses in strictly increasing byte order.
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
            if opts.include_source_markers && is_url_token(trimmed) && !accepted_keys.contains(&key)
            {
                hits.push(Hit {
                    key,
                    word: bounded.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::SourceMarker,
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

    // 2. Broken hyphenated line-wraps (`para- graph`), using an ordered cursor over URL masks.
    let mut broken_masks: Vec<(usize, usize)> = Vec::new();
    if opts.include_artifacts {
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
                broken_masks.push((start, end));
                hits.push(Hit {
                    key,
                    word: matched.to_string(),
                    category: WordReviewCategory::Artifact,
                    reason: WordReviewReason::BrokenHyphen,
                    start,
                    end,
                    auto_suggestion,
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
    let raw_words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    let mut mask_cursor = 0usize;
    let mut i = 0;
    while i < raw_words.len() {
        let (mut start, mut slice) = raw_words[i];
        let mut end = start + slice.len();
        while i + 1 < raw_words.len() {
            let (next_start, next_slice) = raw_words[i + 1];
            let gap = &text[end..next_start];
            let joins_hyphen = gap == "-"
                && slice.chars().any(char::is_alphanumeric)
                && next_slice.chars().any(char::is_alphanumeric);
            let joins_soft_hyphen = !gap.is_empty() && gap.chars().all(|c| c == '\u{00AD}');
            if joins_hyphen || joins_soft_hyphen {
                end = next_start + next_slice.len();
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
        if !trimmed.chars().any(char::is_alphabetic) {
            continue;
        }
        *total_words_scanned += 1;

        let clean_nfc: String = bounded_token_slice(trimmed, MAX_WORD_REVIEW_TOKEN_BYTES)
            .nfc()
            .filter(|&c| c != '\u{00AD}')
            .collect();
        let key = canonical_bounded_key(&clean_nfc);
        if accepted_keys.contains(&key) {
            continue;
        }
        let word_display = bounded_token_slice(trimmed, MAX_WORD_REVIEW_TOKEN_BYTES);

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
            });
            continue;
        }

        // Mixed-digit OCR artifacts (`1t`, `l0ve`, `0f`, `l0ve-story`), excluding `21st-century`.
        if opts.include_artifacts && is_mixed_digit_artifact(&clean_nfc) {
            hits.push(Hit {
                key,
                word: word_display.to_string(),
                category: WordReviewCategory::Artifact,
                reason: WordReviewReason::MixedDigit,
                start,
                end,
                auto_suggestion: None,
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
            if clean_nfc.chars().any(|c| c.is_ascii_digit()) {
                // Allowlisted numeric codes (`20mm`, `1st`, `A4`, `21st-century`).
                if !clean_nfc.contains('-') {
                    continue;
                }
            }
            if !check_with_dictionary(d, &clean_nfc) {
                hits.push(Hit {
                    key,
                    word: word_display.to_string(),
                    category: WordReviewCategory::UnknownWord,
                    reason: WordReviewReason::UnknownWord,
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
struct HitLoc {
    segment_idx: usize,
    start: usize,
    end: usize,
}

struct GroupAccum {
    key: String,
    reason: WordReviewReason,
    category: WordReviewCategory,
    all_capitalized: bool,
    variants: HashMap<String, usize>,
    hits: Vec<HitLoc>,
    auto_suggestion: Option<String>,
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
                    let mut text = String::new();
                    let mut notes = Vec::new();
                    extract_prose_from_inlines(content, &mut text, &mut notes);
                    if text_has_editor_whole_word_match(&text, needle_folded)
                        || notes
                            .iter()
                            .any(|n| text_has_editor_whole_word_match(n, needle_folded))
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
    node_refs: &[NodeRef<'_>],
    unreviewed_shared_caption_assets: &HashSet<AssetId>,
    segments: &[ScopedSegment],
    skipped_code_blocks: usize,
    group: &GroupAccum,
    display_word: &str,
) -> bool {
    if group.reason == WordReviewReason::BrokenHyphen
        || display_word.is_empty()
        || is_url_token(display_word)
        || display_word.contains('\u{00AD}')
    {
        return false;
    }
    // Every occurrence in this group must be matched by literal case-insensitive whole-word search
    // inside its segment (rejecting `_etext_`, NFD vs NFC, soft hyphens, mixed straight/curly `'`).
    let display_folded: Vec<char> = display_word
        .chars()
        .flat_map(editor_search_lowercase)
        .collect();
    let mut own_counts: HashMap<NodeId, usize> = HashMap::new();
    for loc in &group.hits {
        let seg_entry = &segments[loc.segment_idx];
        let seg = &seg_entry.text;
        let raw = &seg[loc.start..loc.end];
        if raw.contains('\u{00AD}') || !on_editor_word_edges(seg, loc.start, loc.end) {
            return false;
        }
        if !raw
            .chars()
            .flat_map(editor_search_lowercase)
            .eq(display_folded.iter().copied())
        {
            return false;
        }
        // When `ReplaceText` over `scope_node_ids` would modify a shared `caption_override` that
        // also belongs to an unreviewed/excluded chapter in editor scope, refuse to certify
        // whole-word replacement in O(1).
        if let Some(ref asset_id) = seg_entry.shared_caption_asset
            && unreviewed_shared_caption_assets.contains(asset_id)
        {
            return false;
        }
        *own_counts
            .entry(node_refs[seg_entry.node_idx].id)
            .or_insert(0) += 1;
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
    let mut expected_by_node: HashMap<NodeId, usize> = HashMap::new();
    expected_node_match_counts(&work.tree, &own_counts, &mut expected_by_node);
    rep.by_node.len() == expected_by_node.len()
        && rep
            .by_node
            .iter()
            .all(|nc| expected_by_node.get(&nc.node_id) == Some(&nc.count))
}

fn deduplicate_scope_ids(scope_node_ids: Option<&[NodeId]>) -> Option<Vec<NodeId>> {
    let ids = scope_node_ids?;
    let mut seen = HashSet::with_capacity(ids.len());
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if seen.insert(id) {
            out.push(id);
        }
    }
    Some(out)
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
    let dedup_scope = deduplicate_scope_ids(options.scope_node_ids.as_deref());
    let (node_refs, segments, skipped_code_blocks) = collect_scoped_segments(
        work,
        image_overrides,
        dedup_scope.as_deref(),
        excluded_node_ids,
        printed_node_ids,
    )?;
    let accepted_keys = build_accepted_key_set(accepted_words);
    let scan_opts = SegmentScanOptions {
        include_artifacts: options.include_artifacts,
        include_source_markers: options.include_source_markers,
        include_unknown_words: options.include_unknown_words,
    };

    let mut total_words_scanned = 0usize;
    let mut groups: HashMap<(WordReviewReason, String), GroupAccum> = HashMap::new();

    for (segment_idx, seg) in segments.iter().enumerate() {
        let hits = scan_segment(
            &seg.text,
            dict,
            &accepted_keys,
            scan_opts,
            &mut total_words_scanned,
        );
        for hit in hits {
            let gkey = (hit.reason, hit.key.clone());
            let loc = HitLoc {
                segment_idx,
                start: hit.start,
                end: hit.end,
            };
            match groups.get_mut(&gkey) {
                Some(acc) => {
                    acc.hits.push(loc);
                    if !starts_uppercase(&hit.word) {
                        acc.all_capitalized = false;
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
                        },
                    );
                }
            }
        }
    }

    let filter_lower = options
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(canonical_bounded_key);

    let mut all_groups: Vec<GroupAccum> = groups
        .into_values()
        .filter(|g| {
            filter_lower.as_ref().is_none_or(|q| {
                g.key.contains(q.as_str())
                    || g.variants
                        .keys()
                        .any(|v| canonical_bounded_key(v).contains(q.as_str()))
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

    let total_groups = all_groups.len();
    let total_occurrences: usize = all_groups.iter().map(|g| g.hits.len()).sum();
    let artifact_groups = all_groups
        .iter()
        .filter(|g| g.category == WordReviewCategory::Artifact)
        .count();
    let unknown_groups = total_groups.saturating_sub(artifact_groups);

    let limit = options.limit.clamp(1, MAX_WORD_REVIEW_GROUPS_PAGE);
    let offset = options.offset.min(total_groups);
    let end = (offset + limit).min(total_groups);
    let has_more = end < total_groups;

    // Snippets, Hunspell suggestions, and `whole_word_replaceable` editor checks run ONLY for
    // the visible paginated slice so large books stay linear and fast.
    let reviewed_node_ids: HashSet<NodeId> = node_refs.iter().map(|n| n.id).collect();
    let unreviewed_shared_caption_assets = collect_unreviewed_shared_caption_assets(
        work,
        image_overrides,
        dedup_scope.as_deref(),
        &reviewed_node_ids,
    );
    let page_groups = all_groups
        .into_iter()
        .skip(offset)
        .take(end - offset)
        .map(|g| {
            let display_word = g.pick_display_word();
            let first = g.hits[0];
            let first_seg = &segments[first.segment_idx];
            let first_node = &node_refs[first_seg.node_idx];
            let (before, matched, after) = snippet_around(&first_seg.text, first.start, first.end);
            let sample = WordReviewSample {
                node_id: first_node.id,
                chapter_title: counted_title(first_node.title, MAX_COUNTED_TITLE_BYTES),
                block_index: first_seg.block_index,
                before,
                matched,
                after,
            };
            let whole_word_replaceable = is_exact_whole_word_replaceable(
                work,
                image_overrides,
                dedup_scope.as_deref(),
                &node_refs,
                &unreviewed_shared_caption_assets,
                &segments,
                skipped_code_blocks,
                &g,
                &display_word,
            );
            let mut suggestions = Vec::new();
            if let Some(auto) = g.auto_suggestion {
                suggestions.push(auto);
            } else if g.reason == WordReviewReason::UnknownWord
                && let Some(d) = dict
            {
                suggestions = d.suggest(&display_word, 5);
            }
            let acceptable = normalize_accepted_word(&display_word).is_ok();
            WordReviewGroup {
                key: g.key,
                word: display_word,
                category: g.category,
                reason: g.reason,
                count: g.hits.len(),
                suggestions,
                sample,
                whole_word_replaceable,
                acceptable,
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
    let want_key = canonical_bounded_key(key);
    let dedup_scope = deduplicate_scope_ids(scope_node_ids);
    let (node_refs, segments, _) = collect_scoped_segments(
        work,
        image_overrides,
        dedup_scope.as_deref(),
        excluded_node_ids,
        printed_node_ids,
    )?;
    let accepted_keys = build_accepted_key_set(accepted_words);
    let mut dummy_words = 0usize;
    let limit = limit.clamp(1, MAX_WORD_OCCURRENCES_PAGE);
    let mut total = 0usize;
    let mut page_locs: Vec<HitLoc> = Vec::with_capacity(limit.min(32));

    for (segment_idx, seg) in segments.iter().enumerate() {
        let hits = scan_segment(&seg.text, dict, &accepted_keys, scan_opts, &mut dummy_words);
        for hit in hits {
            if hit.reason != reason || hit.key != want_key {
                continue;
            }
            if total >= offset && page_locs.len() < limit {
                page_locs.push(HitLoc {
                    segment_idx,
                    start: hit.start,
                    end: hit.end,
                });
            }
            total += 1;
        }
    }

    let items = page_locs
        .into_iter()
        .map(|loc| {
            let seg = &segments[loc.segment_idx];
            let node_ref = &node_refs[seg.node_idx];
            let (before, matched, after) = snippet_around(&seg.text, loc.start, loc.end);
            WordOccurrenceItem {
                node_id: node_ref.id,
                chapter_title: counted_title(node_ref.title, MAX_COUNTED_TITLE_BYTES),
                block_index: seg.block_index,
                before,
                matched,
                after,
            }
        })
        .collect::<Vec<_>>();

    let has_more = offset + items.len() < total;
    Ok(WordOccurrencesReport {
        state_version,
        key: want_key,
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
