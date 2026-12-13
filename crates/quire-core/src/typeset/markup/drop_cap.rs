use std::collections::HashMap;
use std::fmt::Write as _;

use crate::importer::postprocess::is_collapsible_ws;
use crate::model::{
    AssetId, Block, DropCapStyle, Inline, LayoutSpec, LiteraryNode, TextDirection,
    is_verse_paragraph,
};
use crate::typeset::script_fonts::{is_cursive_joining_char, is_rtl_script_char};

enum OpeningLetterScan {
    Pending,
    Found(char),
    Aborted,
}

fn scan_opening_letter(inlines: &[Inline]) -> OpeningLetterScan {
    for inline in inlines {
        match inline {
            Inline::Text(s) => {
                if let Some(first) = s.chars().find(|c| !c.is_whitespace()) {
                    if first.is_alphabetic() {
                        let mut up = first.to_uppercase();
                        let cased = match (up.next(), up.next()) {
                            (Some(single), None) => single,
                            _ => first,
                        };
                        return OpeningLetterScan::Found(cased);
                    }
                    return OpeningLetterScan::Aborted;
                }
            }
            Inline::Emphasis(children) | Inline::Strong(children) => {
                match scan_opening_letter(children) {
                    OpeningLetterScan::Pending => {}
                    done => return done,
                }
            }
            Inline::Superscript(_)
            | Inline::Subscript(_)
            | Inline::Ruby { .. }
            | Inline::Footnote(_)
            | Inline::LineBreak => return OpeningLetterScan::Aborted,
        }
    }
    OpeningLetterScan::Pending
}

/// Returns the uppercased opening drop-cap letter of a chapter/node's first eligible paragraph,
/// matching the exact extraction logic used when rendering drop caps (`CI-6`).
pub fn chapter_opening_letter(node: &LiteraryNode) -> Option<String> {
    for block in &node.blocks {
        if let Block::Paragraph { content, .. } = block
            && let OpeningLetterScan::Found(ch) = scan_opening_letter(content)
        {
            return Some(ch.to_string());
        }
    }
    None
}

use super::assets::PreparedAsset;
use super::craft::Opening;
use super::inlines::{
    emit_inlines, escape_typst_markup, escape_typst_markup_no_wrap, escape_typst_string,
};

enum DropCapToken {
    Word { plain: String, markup: String },
    LineBreak,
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
            DropCapToken::Word { plain, markup } => {
                let _ = write!(out, "(\"{}\", [{}]), ", escape_typst_string(plain), markup);
            }
            DropCapToken::LineBreak => {
                out.push_str("none, ");
            }
        }
    }
    out.push(')');
}

/// Emits a chapter's opening paragraph with its lead-in words styled, when no drop cap took it.
pub(super) fn try_emit_lead_in_paragraph(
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

pub(super) fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    override_cfg: Option<&crate::model::ChapterOverride>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    opening: &Opening,
) -> bool {
    let cap_cfg: Option<(String, u8, f64)> =
        if let Some(asset_id) = override_cfg.and_then(|o| o.drop_cap_asset.as_ref()) {
            prepared_assets.get(asset_id).map(|pa| {
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    3,
                    2.0,
                )
            })
        } else {
            None
        };

    if cap_cfg.is_none() && matches!(layout.drop_cap, DropCapStyle::None) {
        return false;
    }

    let Some((Some(initial_letter), tokens)) = extract_tokens(inlines, true) else {
        return false;
    };
    let word_count = tokens
        .iter()
        .filter(|t| matches!(t, DropCapToken::Word { .. }))
        .count();
    if !initial_can_split(initial_letter, layout) || word_count < 5 {
        return false;
    }

    let (cap_expr, lines, gap_mm) = if let Some(cfg) = cap_cfg {
        cfg
    } else {
        match &layout.drop_cap {
            DropCapStyle::None => return false,
            DropCapStyle::Typographic { lines, gap_mm, .. } => {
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
                    (*lines).clamp(2, 5),
                    *gap_mm,
                )
            }
            DropCapStyle::WoodcutImages {
                assets_by_letter,
                lines,
                gap_mm,
            } => {
                let Some(asset_id) = assets_by_letter.get(&initial_letter) else {
                    return false;
                };
                let Some(pa) = prepared_assets.get(asset_id) else {
                    return false;
                };
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    (*lines).clamp(2, 5),
                    *gap_mm,
                )
            }
        }
    };

    // Scale drop-cap lines down gently on very short opening paragraphs so they wrap cleanly.
    let eff_lines = if word_count < 12 { lines.min(2) } else { lines };

    let lead = if lead_in_applies(inlines, Some(initial_letter), layout) {
        opening.lead_args()
    } else {
        String::new()
    };
    let _ = write!(
        out,
        "#quire-dropcap({cap_expr}, lines: {eff_lines}, gap: {gap_mm:.2}mm{lead}, "
    );
    write_tokens(out, &tokens);
    out.push_str(")\n\n");
    true
}

/// Splits a paragraph into word tokens, preserving inline emphasis/strong formatting,
/// non-breaking spaces, and forced line breaks. With `split_initial`, the leading alphabetic
/// letter is taken out as the drop-cap initial, and a paragraph that opens with anything else
/// yields `None`.
fn extract_tokens(
    inlines: &[Inline],
    split_initial: bool,
) -> Option<(Option<char>, Vec<DropCapToken>)> {
    let mut initial: Option<char> = None;
    let mut aborted = false;
    let mut tokens: Vec<DropCapToken> = Vec::new();
    let mut cur_plain = String::new();
    let mut cur_markup = String::new();

    fn flush(cur_plain: &mut String, cur_markup: &mut String, tokens: &mut Vec<DropCapToken>) {
        if !cur_plain.is_empty() || !cur_markup.is_empty() {
            tokens.push(DropCapToken::Word {
                plain: std::mem::take(cur_plain),
                markup: std::mem::take(cur_markup),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        inlines: &[Inline],
        em: bool,
        strong: bool,
        split: bool,
        initial: &mut Option<char>,
        aborted: &mut bool,
        cur_plain: &mut String,
        cur_markup: &mut String,
        tokens: &mut Vec<DropCapToken>,
    ) {
        for inline in inlines {
            if *aborted {
                return;
            }
            match inline {
                Inline::Text(s) => {
                    let mut chars = s.chars().peekable();
                    if split && initial.is_none() {
                        while chars.peek().is_some_and(|c| c.is_whitespace()) {
                            chars.next();
                        }
                        if let Some(first) = chars.next() {
                            if first.is_alphabetic() {
                                let mut up = first.to_uppercase();
                                let cased = match (up.next(), up.next()) {
                                    (Some(single), None) => single,
                                    _ => first,
                                };
                                *initial = Some(cased);
                                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                                    chars.next();
                                }
                            } else {
                                *aborted = true;
                                return;
                            }
                        }
                    }
                    let mut seg = String::new();
                    let push_seg =
                        |seg: &mut String, cur_plain: &mut String, cur_markup: &mut String| {
                            if seg.is_empty() {
                                return;
                            }
                            cur_plain.push_str(seg);
                            let esc = escape_typst_markup(seg);
                            match (em, strong) {
                                (true, true) => {
                                    cur_markup.push_str("#strong[#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push_str("]]");
                                }
                                (true, false) => {
                                    cur_markup.push_str("#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, true) => {
                                    cur_markup.push_str("#strong[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, false) => cur_markup.push_str(&esc),
                            }
                            seg.clear();
                        };

                    for ch in chars {
                        if is_collapsible_ws(ch) {
                            push_seg(&mut seg, cur_plain, cur_markup);
                            flush(cur_plain, cur_markup, tokens);
                        } else {
                            seg.push(ch);
                        }
                    }
                    push_seg(&mut seg, cur_plain, cur_markup);
                }
                Inline::Superscript(s) => {
                    if split && initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#super[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Subscript(s) => {
                    if split && initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#sub[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Ruby { base, annotation } => {
                    if split && initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(base);
                    cur_markup.push_str("#quire-ruby[");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(base));
                    cur_markup.push_str("][");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(annotation));
                    cur_markup.push(']');
                }
                Inline::Footnote(children) => {
                    if split && initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    let mut fn_buf = String::new();
                    emit_inlines(&mut fn_buf, children);
                    cur_markup.push_str("#footnote[");
                    cur_markup.push_str(&fn_buf);
                    cur_markup.push(']');
                }
                Inline::Emphasis(children) => {
                    walk(
                        children, true, strong, split, initial, aborted, cur_plain, cur_markup,
                        tokens,
                    );
                }
                Inline::Strong(children) => {
                    walk(
                        children, em, true, split, initial, aborted, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::LineBreak => {
                    if split && initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    flush(cur_plain, cur_markup, tokens);
                    tokens.push(DropCapToken::LineBreak);
                }
            }
        }
    }

    walk(
        inlines,
        false,
        false,
        split_initial,
        &mut initial,
        &mut aborted,
        &mut cur_plain,
        &mut cur_markup,
        &mut tokens,
    );
    if aborted {
        return None;
    }
    flush(&mut cur_plain, &mut cur_markup, &mut tokens);
    while matches!(tokens.last(), Some(DropCapToken::LineBreak)) {
        tokens.pop();
    }
    if split_initial {
        return initial.map(|ch| (Some(ch), tokens));
    }
    let lead = tokens
        .iter()
        .take_while(|t| matches!(t, DropCapToken::LineBreak))
        .count();
    tokens.drain(..lead);
    Some((None, tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_drop_cap_uppercases_non_ascii_initials_and_preserves_multi_char_casing() {
        let initial = |text: &str| {
            extract_tokens(&[Inline::Text(text.into())], true)
                .unwrap()
                .0
        };
        assert_eq!(initial("éclair across the hills"), Some('É'));
        assert_eq!(initial("über den Wolken"), Some('Ü'));
        // Multi-char uppercase (ß -> SS) keeps original single scalar safely.
        assert_eq!(initial("ßeta"), Some('ß'));
    }

    #[test]
    fn fast_opening_letter_scan_matches_extract_tokens_across_inline_shapes() {
        let cases: Vec<Vec<Inline>> = vec![
            vec![],
            vec![Inline::Text("   \t\n".into())],
            vec![Inline::Text("   hello world".into())],
            vec![Inline::Text("  \"quoted\" start".into())],
            vec![
                Inline::Text("  ".into()),
                Inline::Emphasis(vec![Inline::Text("éclair".into())]),
            ],
            vec![Inline::Strong(vec![
                Inline::Text(" ".into()),
                Inline::LineBreak,
                Inline::Text("A".into()),
            ])],
            vec![
                Inline::Emphasis(vec![]),
                Inline::Strong(vec![Inline::Text("ßeta".into())]),
            ],
            vec![
                Inline::Superscript("1".into()),
                Inline::Text("After".into()),
            ],
            vec![
                Inline::Footnote(vec![Inline::Text("Note".into())]),
                Inline::Text("Text".into()),
            ],
            vec![Inline::Ruby {
                base: "漢".into(),
                annotation: "かん".into(),
            }],
        ];
        for inlines in &cases {
            let expected = extract_tokens(inlines, true).and_then(|(c, _)| c);
            let actual = match scan_opening_letter(inlines) {
                OpeningLetterScan::Found(c) => Some(c),
                OpeningLetterScan::Pending | OpeningLetterScan::Aborted => None,
            };
            assert_eq!(actual, expected, "mismatch for {inlines:?}");
        }
    }
}
