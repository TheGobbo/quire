use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use unicode_normalization::UnicodeNormalization;

use super::assets::PreparedAsset;
use super::craft::Opening;
use super::inlines::{
    continues_grapheme, emit_inlines, escape_typst_markup, escape_typst_markup_no_wrap,
    escape_typst_string, next_grapheme_cluster,
};
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::importer::postprocess::is_collapsible_ws;
use crate::model::bounds::{DROP_CAP_GAP_DEFAULT_MM, DROP_CAP_LINES_DEFAULT};
use crate::model::layout::uppercase_initial;
use crate::model::{
    AssetId, Block, DropCapStyle, ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId,
    TextDirection, initial_asset_letter, is_verse_paragraph,
};
use crate::typeset::script_fonts::{is_cursive_joining_char, is_rtl_script_char};

/// A styled run can end halfway through a grapheme. In that case leave the whole
/// opening in the paragraph instead of detaching a mark in the following run.
fn first_initial(inlines: &[Inline]) -> Option<char> {
    use std::ops::ControlFlow::{self, Break, Continue};

    fn visit(inlines: &[Inline], pending: &mut Option<char>) -> ControlFlow<Option<char>> {
        for inline in inlines {
            match inline {
                Inline::Text(s) => {
                    if let Some(letter) = *pending {
                        if let Some(next) = s.chars().next() {
                            return Break((!continues_grapheme(letter, next)).then_some(letter));
                        }
                        continue;
                    }
                    let text = s.trim_start();
                    if text.is_empty() {
                        continue;
                    }
                    let (cluster, rest) = next_grapheme_cluster(text);
                    let mut chars = cluster.nfc();
                    let Some(ch) = chars.next().filter(|c| c.is_alphabetic()) else {
                        return Break(None);
                    };
                    if chars.next().is_some() {
                        return Break(None);
                    }
                    let letter = uppercase_initial(ch);
                    if !rest.is_empty() {
                        return Break(Some(letter));
                    }
                    *pending = Some(letter);
                }
                Inline::Emphasis(children) | Inline::Strong(children) => visit(children, pending)?,
                Inline::Superscript(s) | Inline::Subscript(s)
                    if !s.chars().any(|c| !is_collapsible_ws(c)) =>
                {
                    if let Some(letter) = *pending
                        && let Some(next) = s.chars().next()
                    {
                        return Break((!continues_grapheme(letter, next)).then_some(letter));
                    }
                    continue;
                }
                Inline::Ruby { base, annotation }
                    if !base.chars().any(|c| !is_collapsible_ws(c))
                        && !annotation.chars().any(|c| !is_collapsible_ws(c)) =>
                {
                    if let Some(letter) = *pending
                        && let Some(next) =
                            base.chars().next().or_else(|| annotation.chars().next())
                    {
                        return Break((!continues_grapheme(letter, next)).then_some(letter));
                    }
                    continue;
                }
                Inline::Superscript(_)
                | Inline::Subscript(_)
                | Inline::Ruby { .. }
                | Inline::Footnote(_)
                | Inline::LineBreak => return Break(*pending),
            }
        }
        Continue(())
    }

    let mut pending = None;
    match visit(inlines, &mut pending) {
        Break(result) => result,
        Continue(()) => pending,
    }
}

/// Only the first visible unaligned paragraph in the body can receive an initial. A visible
/// illustration consumes its paired caption, while hiding it puts the caption back in flow.
fn opening_paragraph<'a>(
    node: &'a LiteraryNode,
    images: &BTreeMap<AssetId, ImageSpec>,
) -> Option<(usize, &'a [Inline])> {
    for (index, block) in node.blocks.iter().enumerate() {
        if let Block::Paragraph {
            content,
            align: None,
        } = block
        {
            if !crate::model::inlines_have_visible_content(content) {
                continue;
            }
            if index > 0
                && let Block::Image { asset_id, .. } = &node.blocks[index - 1]
                && images
                    .get(asset_id)
                    .unwrap_or(ImageSpec::default_ref())
                    .printed_caption_at(node.id, &[], &node.blocks, index - 1)
                    .1
            {
                continue;
            }
            return Some((index, content));
        }
    }
    None
}

pub(crate) fn opening_letter(
    node: &LiteraryNode,
    images: &BTreeMap<AssetId, ImageSpec>,
) -> Option<char> {
    let (_, inlines) = opening_paragraph(node, images)?;
    first_initial(inlines)
}

/// Returns the uppercase chapter initial with default illustration placement.
pub fn chapter_opening_letter(node: &LiteraryNode) -> Option<String> {
    opening_letter(node, &BTreeMap::new()).map(|ch| ch.to_string())
}

enum DropCapToken {
    Word {
        plain: String,
        markup: String,
        space_before: bool,
        footnote: String,
    },
    LineBreak,
}

fn is_cjk_or_unspaced_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x2E80..=0x9FFF // CJK Radicals, Symbols, Hiragana, Katakana, Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFE30..=0xFE4F // CJK Compatibility Forms
            | 0xFF00..=0xFFEF // Fullwidth & Halfwidth Forms
            | 0x20000..=0x2FA1F // CJK Extensions
    )
}

fn is_opening_kinsoku(ch: char) -> bool {
    matches!(
        ch,
        '「' | '『' | '（' | '【' | '〈' | '《' | '〔' | '［' | '｛' | '“' | '‘'
    )
}

fn is_closing_kinsoku(ch: char) -> bool {
    matches!(
        ch,
        '。' | '、'
            | '，'
            | '．'
            | '」'
            | '』'
            | '）'
            | '】'
            | '〉'
            | '》'
            | '〕'
            | '］'
            | '｝'
            | '！'
            | '？'
            | '：'
            | '；'
            | '・'
            | 'ー'
            | '々'
            | 'ゝ'
            | 'ゞ'
            | 'ヽ'
            | 'ヾ'
            | '”'
            | '’'
            | '.'
            | ','
            | '!'
            | '?'
            | ';'
            | ':'
    )
}

/// Whether an opening that starts with `initial` can be split from the rest of its word: a
/// cursive-joining letter (Arabic, Syriac) must stay joined, and a letter whose script runs
/// against the book's `text_direction` would land at the wrong end of its word.
fn initial_can_split(initial: char, layout: &LayoutSpec) -> bool {
    let dir_mismatch = match layout.text_direction {
        TextDirection::Ltr => is_rtl_script_char(initial),
        TextDirection::Rtl => !is_rtl_script_char(initial),
    };
    !is_cursive_joining_char(initial) && !dir_mismatch
}

/// Whether the opening lead-in may restyle this paragraph: capitals mean nothing to
/// right-to-left and cursive-joining scripts, and verse keeps its own lines.
fn lead_in_applies(inlines: &[Inline], initial: Option<char>, layout: &LayoutSpec) -> bool {
    layout.text_direction == TextDirection::Ltr
        && !is_verse_paragraph(inlines)
        && initial.is_none_or(|ch| initial_can_split(ch, layout))
}

fn write_tokens(out: &mut String, tokens: &[DropCapToken]) {
    out.push('(');
    for token in tokens {
        match token {
            DropCapToken::Word {
                plain,
                markup,
                space_before,
                footnote,
            } => {
                let _ = write!(
                    out,
                    "(\"{}\", [{}], {space_before}, [{}]), ",
                    escape_typst_string(plain),
                    markup,
                    footnote,
                );
            }
            DropCapToken::LineBreak => {
                out.push_str("none, ");
            }
        }
    }
    out.push(')');
}

/// Emits a chapter's opening paragraph with its lead-in words styled, when no drop cap took it.
fn try_emit_lead_in_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    opening: &Opening,
) -> bool {
    let Some(ref lead) = opening.lead else {
        return false;
    };
    let Some((_, tokens)) = extract_tokens(inlines, false) else {
        return false;
    };
    let first = inlines_first_letter(inlines);
    if tokens.is_empty() || !lead_in_applies(inlines, first, layout) {
        return false;
    }
    let _ = write!(
        out,
        "#quire-lead-in({lead}, words: {}, ",
        opening.lead_words
    );
    write_tokens(out, &tokens);
    out.push_str(")\n\n");
    true
}

fn inlines_first_letter(inlines: &[Inline]) -> Option<char> {
    inlines.iter().find_map(|inline| match inline {
        Inline::Text(t) => t.chars().find(|c| c.is_alphabetic()),
        Inline::Emphasis(ch) | Inline::Strong(ch) => inlines_first_letter(ch),
        _ => None,
    })
}

struct ImageCap<'a> {
    asset: &'a AssetId,
    override_node: Option<NodeId>,
    expected: Option<char>,
    lines: u8,
    gap_mm: f64,
}

/// Resolve an image from the actual opening and report a skipped selection before
/// falling back to the original paragraph, including any configured lead-in.
pub(super) fn render_opening(
    node: &LiteraryNode,
    layout: &LayoutSpec,
    images: &BTreeMap<AssetId, ImageSpec>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    opening: &Opening,
    warnings: &mut Vec<StructuredWarning>,
) -> Option<(usize, String)> {
    let chapter = layout.chapter_overrides.get(&node.id);
    let override_asset = chapter.and_then(|c| c.drop_cap_asset.as_ref());
    if override_asset.is_none()
        && matches!(layout.drop_cap, DropCapStyle::None)
        && opening.lead.is_none()
    {
        return None;
    }

    let paragraph = opening_paragraph(node, images);
    let image = image_cap(node, layout, paragraph);
    let mut out = String::new();
    if let Some((index, inlines)) = paragraph
        && try_emit_drop_cap_paragraph(
            &mut out,
            inlines,
            layout,
            image.as_ref(),
            prepared_assets,
            opening,
        )
    {
        return Some((index, out));
    }
    if let Some(ImageCap { asset, .. }) = image {
        warnings.push(StructuredWarning::from(WarningDetail::DropCapSkipped {
            node_id: node.id.0,
            asset_id: asset.0.clone(),
        }));
    }
    let (index, inlines) = paragraph?;
    try_emit_lead_in_paragraph(&mut out, inlines, layout, opening).then_some((index, out))
}

fn image_cap<'a>(
    node: &LiteraryNode,
    layout: &'a LayoutSpec,
    paragraph: Option<(usize, &[Inline])>,
) -> Option<ImageCap<'a>> {
    let chapter = layout.chapter_overrides.get(&node.id);
    if let Some(asset) = chapter.and_then(|c| c.drop_cap_asset.as_ref()) {
        let expected = chapter.and_then(|c| c.expected_initial());
        Some(ImageCap {
            asset,
            override_node: Some(node.id),
            expected,
            lines: DROP_CAP_LINES_DEFAULT as u8,
            gap_mm: DROP_CAP_GAP_DEFAULT_MM,
        })
    } else if let DropCapStyle::WoodcutImages {
        assets_by_letter,
        lines,
        gap_mm,
    } = &layout.drop_cap
    {
        paragraph.and_then(|(_, inlines)| {
            let letter = first_initial(inlines)?;
            Some(ImageCap {
                asset: assets_by_letter.get(&letter)?,
                override_node: None,
                expected: Some(letter),
                lines: *lines,
                gap_mm: *gap_mm,
            })
        })
    } else {
        None
    }
}

fn initial_tokens(
    inlines: &[Inline],
    layout: &LayoutSpec,
    image: Option<&ImageCap<'_>>,
) -> Option<(char, Vec<DropCapToken>, u8)> {
    let (Some(initial), tokens) = extract_tokens(inlines, true)? else {
        return None;
    };
    let word_count = tokens
        .iter()
        .filter(|t| matches!(t, DropCapToken::Word { .. }))
        .count();
    if !initial_can_split(initial, layout) || word_count < 5 {
        return None;
    }
    let lines = if let Some(cap) = image {
        if cap.expected != Some(initial)
            || initial_asset_letter(&cap.asset.0).is_some_and(|named| named != initial)
        {
            return None;
        }
        cap.lines
    } else if let DropCapStyle::Typographic { lines, .. } = &layout.drop_cap {
        *lines
    } else {
        return None;
    };
    // Short openings use two lines even when the requested cap is taller.
    let lines = if word_count < 12 {
        2
    } else {
        lines.clamp(2, 5)
    };
    Some((initial, tokens, lines))
}

pub(crate) fn printed_initial<'a>(
    node: &LiteraryNode,
    layout: &'a LayoutSpec,
    images: &BTreeMap<AssetId, ImageSpec>,
) -> Option<(&'a AssetId, u8)> {
    if !matches!(layout.drop_cap, DropCapStyle::WoodcutImages { .. })
        && layout
            .chapter_overrides
            .get(&node.id)
            .is_none_or(|c| c.drop_cap_asset.is_none())
    {
        return None;
    }
    let paragraph = opening_paragraph(node, images)?;
    let cap = image_cap(node, layout, Some(paragraph))?;
    let (_, _, lines) = initial_tokens(paragraph.1, layout, Some(&cap))?;
    Some((cap.asset, lines))
}

fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    image: Option<&ImageCap<'_>>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    opening: &Opening,
) -> bool {
    if image.is_none() && !matches!(layout.drop_cap, DropCapStyle::Typographic { .. }) {
        return false;
    }

    let Some((initial_letter, tokens, eff_lines)) = initial_tokens(inlines, layout, image) else {
        return false;
    };

    let (cap_expr, gap_mm) = if let Some(cap) = image {
        let Some(pa) = prepared_assets.get(cap.asset) else {
            return false;
        };
        (
            format!(
                "image(\"{}\", height: 100%)",
                escape_typst_string(&pa.vpath)
            ),
            cap.gap_mm,
        )
    } else if let DropCapStyle::Typographic { gap_mm, .. } = &layout.drop_cap {
        let fill = opening
            .cap_fill
            .as_deref()
            .map(|paint| format!(", fill: {paint}"))
            .unwrap_or_default();
        (
            format!(
                "(letter: [{}], font: {}{fill})",
                escape_typst_markup(&initial_letter.to_string()),
                opening.cap_font,
            ),
            *gap_mm,
        )
    } else {
        return false;
    };

    let lead = if lead_in_applies(inlines, Some(initial_letter), layout) {
        opening.lead_args()
    } else {
        String::new()
    };
    let _ = write!(
        out,
        "#quire-dropcap({cap_expr}, lines: {eff_lines}, gap: {gap_mm:.2}mm{lead}, "
    );
    if let Some(cap) = image {
        let owner = cap
            .override_node
            .map_or_else(|| "none".into(), |node| node.0.to_string());
        let _ = write!(
            out,
            "marker: [#metadata((kind: \"illustrated-initial\", asset: \"{}\", id: {owner}, lines: {eff_lines})) <quire-marker>], ",
            escape_typst_string(&cap.asset.0),
        );
    }
    write_tokens(out, &tokens);
    out.push_str(")\n\n");
    true
}

/// Splits a paragraph into measurable tokens, preserving inline emphasis/strong formatting,
/// non-breaking spaces, forced line breaks, trailing footnotes (kept outside `lead(...)` so they
/// are neither measured nor uppercased), and character/kinsoku boundaries in unspaced scripts
/// (CJK, Thai, Lao, Khmer, Myanmar). With `split_initial`, the leading alphabetic letter is taken
/// out as the drop-cap initial, and a paragraph that opens with anything else yields `None`.
fn extract_tokens(
    inlines: &[Inline],
    split_initial: bool,
) -> Option<(Option<char>, Vec<DropCapToken>)> {
    let initial = if split_initial {
        Some(first_initial(inlines)?)
    } else {
        None
    };
    struct TokState {
        split: bool,
        tokens: Vec<DropCapToken>,
        cur_plain: String,
        cur_markup: String,
        cur_footnote: String,
        next_space_before: bool,
        last_was_cjk_open: bool,
        last_was_cjk: bool,
    }

    impl TokState {
        fn has_cur(&self) -> bool {
            !self.cur_plain.is_empty()
                || !self.cur_markup.is_empty()
                || !self.cur_footnote.is_empty()
        }

        fn flush(&mut self, space_after: bool) {
            if self.has_cur() {
                self.tokens.push(DropCapToken::Word {
                    plain: std::mem::take(&mut self.cur_plain),
                    markup: std::mem::take(&mut self.cur_markup),
                    space_before: self.next_space_before,
                    footnote: std::mem::take(&mut self.cur_footnote),
                });
                self.next_space_before = space_after;
                self.last_was_cjk_open = false;
                self.last_was_cjk = false;
            } else if space_after && !self.tokens.is_empty() {
                self.next_space_before = true;
            }
        }

        fn push_styled_seg(&mut self, seg: &str, em: bool, strong: bool) {
            if seg.is_empty() {
                return;
            }
            self.cur_plain.push_str(seg);
            let esc = escape_typst_markup(seg);
            match (em, strong) {
                (true, true) => {
                    self.cur_markup.push_str("#strong[#emph[");
                    self.cur_markup.push_str(&esc);
                    self.cur_markup.push_str("]]");
                }
                (true, false) => {
                    self.cur_markup.push_str("#emph[");
                    self.cur_markup.push_str(&esc);
                    self.cur_markup.push(']');
                }
                (false, true) => {
                    self.cur_markup.push_str("#strong[");
                    self.cur_markup.push_str(&esc);
                    self.cur_markup.push(']');
                }
                (false, false) => self.cur_markup.push_str(&esc),
            }
        }
    }

    fn walk(inlines: &[Inline], em: bool, strong: bool, st: &mut TokState) {
        for inline in inlines {
            match inline {
                Inline::Text(s) => {
                    let text = if st.split {
                        let text = s.trim_start();
                        if text.is_empty() {
                            continue;
                        }
                        st.split = false;
                        next_grapheme_cluster(text).1.trim_start()
                    } else {
                        s
                    };
                    let mut chars = text.chars().peekable();
                    let mut seg = String::new();
                    while let Some(ch) = chars.next() {
                        if is_collapsible_ws(ch) {
                            st.push_styled_seg(&seg, em, strong);
                            seg.clear();
                            st.flush(true);
                            continue;
                        }
                        let ch_cjk = is_cjk_or_unspaced_char(ch);
                        if ch_cjk {
                            if is_closing_kinsoku(ch) {
                                // Attach closing punctuation to the current token (or last token if
                                // we just split on a preceding CJK character).
                                seg.push(ch);
                                st.last_was_cjk = true;
                                st.last_was_cjk_open = false;
                            } else if is_opening_kinsoku(ch) {
                                // Break BEFORE an opening CJK bracket, keeping it attached to the
                                // following character.
                                st.push_styled_seg(&seg, em, strong);
                                seg.clear();
                                if st.has_cur() && !st.last_was_cjk_open {
                                    st.flush(false);
                                }
                                seg.push(ch);
                                st.last_was_cjk = true;
                                st.last_was_cjk_open = true;
                            } else {
                                // Break before this CJK character unless glued to an opening
                                // bracket, then emit it and break after unless followed by closing
                                // kinsoku punctuation.
                                st.push_styled_seg(&seg, em, strong);
                                seg.clear();
                                if st.has_cur() && !st.last_was_cjk_open {
                                    st.flush(false);
                                }
                                seg.push(ch);
                                st.push_styled_seg(&seg, em, strong);
                                seg.clear();
                                st.last_was_cjk = true;
                                st.last_was_cjk_open = false;
                                if chars.peek().is_some_and(|&n| !is_closing_kinsoku(n)) {
                                    st.flush(false);
                                }
                            }
                        } else {
                            // Transitioning from unspaced CJK text into a Latin word splits
                            // cleanly without inserting a space (unless closing punctuation).
                            if st.last_was_cjk && !st.last_was_cjk_open && !is_closing_kinsoku(ch) {
                                st.push_styled_seg(&seg, em, strong);
                                seg.clear();
                                st.flush(false);
                            }
                            seg.push(ch);
                            st.last_was_cjk = false;
                            st.last_was_cjk_open = false;
                        }
                    }
                    st.push_styled_seg(&seg, em, strong);
                }
                Inline::Superscript(s) => {
                    if !s.chars().any(|c| !is_collapsible_ws(c)) {
                        if !s.is_empty() && st.has_cur() {
                            st.flush(true);
                        }
                        continue;
                    }
                    st.cur_plain.push_str(s);
                    st.cur_markup.push_str("#super[");
                    st.cur_markup.push_str(&escape_typst_markup(s));
                    st.cur_markup.push(']');
                    st.last_was_cjk = false;
                    st.last_was_cjk_open = false;
                }
                Inline::Subscript(s) => {
                    if !s.chars().any(|c| !is_collapsible_ws(c)) {
                        if !s.is_empty() && st.has_cur() {
                            st.flush(true);
                        }
                        continue;
                    }
                    st.cur_plain.push_str(s);
                    st.cur_markup.push_str("#sub[");
                    st.cur_markup.push_str(&escape_typst_markup(s));
                    st.cur_markup.push(']');
                    st.last_was_cjk = false;
                    st.last_was_cjk_open = false;
                }
                Inline::Ruby { base, annotation } => {
                    if !base.chars().any(|c| !is_collapsible_ws(c))
                        && !annotation.chars().any(|c| !is_collapsible_ws(c))
                    {
                        if (!base.is_empty() || !annotation.is_empty()) && st.has_cur() {
                            st.flush(true);
                        }
                        continue;
                    }
                    if st.has_cur() && !st.last_was_cjk_open {
                        st.flush(false);
                    }
                    st.cur_plain.push_str(base);
                    st.cur_markup.push_str("#quire-ruby[");
                    st.cur_markup.push_str(&escape_typst_markup_no_wrap(base));
                    st.cur_markup.push_str("][");
                    st.cur_markup
                        .push_str(&escape_typst_markup_no_wrap(annotation));
                    st.cur_markup.push(']');
                    st.last_was_cjk = true;
                    st.last_was_cjk_open = false;
                }
                Inline::Footnote(children) => {
                    let mut fn_buf = String::new();
                    emit_inlines(&mut fn_buf, children);
                    st.cur_footnote.push_str("#footnote[");
                    st.cur_footnote.push_str(&fn_buf);
                    st.cur_footnote.push(']');
                }
                Inline::Emphasis(children) => {
                    walk(children, true, strong, st);
                }
                Inline::Strong(children) => {
                    walk(children, em, true, st);
                }
                Inline::LineBreak => {
                    st.flush(false);
                    st.tokens.push(DropCapToken::LineBreak);
                    st.next_space_before = false;
                }
            }
        }
    }

    let mut st = TokState {
        split: split_initial,
        tokens: Vec::new(),
        cur_plain: String::new(),
        cur_markup: String::new(),
        cur_footnote: String::new(),
        next_space_before: false,
        last_was_cjk_open: false,
        last_was_cjk: false,
    };
    walk(inlines, false, false, &mut st);
    st.flush(false);
    while matches!(st.tokens.last(), Some(DropCapToken::LineBreak)) {
        st.tokens.pop();
    }
    if split_initial {
        return Some((initial, st.tokens));
    }
    let lead = st
        .tokens
        .iter()
        .take_while(|t| matches!(t, DropCapToken::LineBreak))
        .count();
    st.tokens.drain(..lead);
    Some((None, st.tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_artwork_uses_only_unambiguous_letter_tokens() {
        for ch in 'a'..='z' {
            let upper = ch.to_ascii_uppercase();
            for name in [
                ch.to_string(),
                format!("init-{ch}"),
                format!("dropcap_{upper}"),
                format!("{ch}_ornate"),
                format!("initials/{upper}.svg"),
                format!(r"letters\{ch}.PNG"),
                format!("  {upper} ornate.png "),
                format!("init {upper}.png"),
            ] {
                assert_eq!(initial_asset_letter(&name), Some(upper), "{name}");
            }
        }
        for name in ["", "1234", "Antique", "A-B", "init-ab", "initials/abc.svg"] {
            assert_eq!(initial_asset_letter(name), None, "{name}");
        }
    }

    #[test]
    fn explicit_letter_conflicts_keep_the_source_word_for_book_and_legacy_chapter_art() {
        use super::super::craft::SmallCaps;
        use crate::model::{ChapterOverride, NodeId, NodeKind};

        let node = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Dawn".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Before the sun rose the family crossed the river.".into(),
            )])],
            children: vec![],
        };
        for (name, matches) in [("init-a", false), ("initials/B.svg", true)] {
            let asset = AssetId(name.into());
            let prepared = HashMap::from([(
                asset.clone(),
                PreparedAsset {
                    vpath: "/initial.svg".into(),
                    width_px: None,
                    height_px: None,
                    intrinsic_size: None,
                    faded_vpaths: Default::default(),
                },
            )]);
            for chapter in [false, true] {
                let mut layout = LayoutSpec::default();
                if chapter {
                    layout.chapter_overrides.insert(
                        node.id,
                        ChapterOverride {
                            drop_cap_asset: Some(asset.clone()),
                            ..Default::default()
                        },
                    );
                } else {
                    layout.drop_cap = DropCapStyle::WoodcutImages {
                        assets_by_letter: BTreeMap::from([('B', asset.clone())]),
                        lines: 3,
                        gap_mm: 2.0,
                    };
                }
                let opening = Opening::new(&layout, SmallCaps { real: false }, String::new());
                let mut warnings = Vec::new();
                let rendered = render_opening(
                    &node,
                    &layout,
                    &BTreeMap::new(),
                    &prepared,
                    &opening,
                    &mut warnings,
                );
                assert_eq!(rendered.is_some(), matches, "{name} chapter={chapter}");
                assert_eq!(warnings.is_empty(), matches, "{name} chapter={chapter}");
            }
        }
    }

    #[test]
    fn extract_drop_cap_uppercases_non_ascii_initials_and_preserves_multi_char_casing() {
        let initial = |text: &str| {
            extract_tokens(&[Inline::Text(text.into())], true)
                .unwrap()
                .0
        };
        assert_eq!(initial("éclair across the hills"), Some('É'));
        assert_eq!(initial("e\u{301}clair across the hills"), Some('É'));
        assert_eq!(initial("über den Wolken"), Some('Ü'));
        // Multi-char uppercase (ß -> SS) keeps original single scalar safely.
        assert_eq!(initial("ßeta"), Some('ß'));
    }

    #[test]
    fn opening_letter_requires_a_leading_alphabetic_cluster() {
        for (inlines, expected) in [
            (vec![], None),
            (vec![Inline::Text("   \t\n".into())], None),
            (vec![Inline::Text("   hello world".into())], Some('H')),
            (vec![Inline::Text("   a\u{301}gua".into())], Some('Á')),
            (vec![Inline::Text("   b\u{301}eta".into())], None),
            (vec![Inline::Text("  \"quoted\" start".into())], None),
            (
                vec![
                    Inline::Text("  ".into()),
                    Inline::Emphasis(vec![Inline::Text("éclair".into())]),
                ],
                Some('É'),
            ),
            (
                vec![Inline::Strong(vec![
                    Inline::Text(" ".into()),
                    Inline::LineBreak,
                    Inline::Text("A".into()),
                ])],
                None,
            ),
            (
                vec![
                    Inline::Emphasis(vec![]),
                    Inline::Strong(vec![Inline::Text("ßeta".into())]),
                ],
                Some('ß'),
            ),
            (
                vec![
                    Inline::Superscript("1".into()),
                    Inline::Text("After".into()),
                ],
                None,
            ),
            (
                vec![
                    Inline::Footnote(vec![Inline::Text("Note".into())]),
                    Inline::Text("Text".into()),
                ],
                None,
            ),
            (
                vec![Inline::Ruby {
                    base: "漢".into(),
                    annotation: "かん".into(),
                }],
                None,
            ),
        ] {
            assert_eq!(first_initial(&inlines), expected, "{inlines:?}");
        }
    }

    #[test]
    fn styled_runs_can_split_words_but_never_the_initial_cluster() {
        for (first, tail, expected) in [
            ("a", "gua", Some('A')),
            ("e\u{301}", "clair", Some('É')),
            ("A", "\u{301}gua", None),
            ("e\u{301}", "\u{323}clair", None),
            ("\u{1100}", "\u{1161}나다", None),
        ] {
            let inlines = [
                Inline::Strong(vec![Inline::Emphasis(vec![Inline::Text(first.into())])]),
                Inline::Text(String::new()),
                Inline::Emphasis(vec![Inline::Text(format!("{tail} across the hills"))]),
            ];
            assert_eq!(first_initial(&inlines), expected, "{inlines:?}");
            let split = extract_tokens(&inlines, true);
            if let Some(letter) = expected {
                let (initial, tokens) = split.expect("complete initial");
                assert_eq!(initial, Some(letter));
                let DropCapToken::Word { plain, markup, .. } = &tokens[0] else {
                    panic!("missing styled remainder")
                };
                assert_eq!(plain, tail);
                assert!(markup.contains(tail) && markup != tail);
            } else {
                assert!(split.is_none(), "split cluster: {inlines:?}");
            }
        }
    }
}
