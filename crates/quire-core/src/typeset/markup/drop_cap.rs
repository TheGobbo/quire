use std::collections::HashMap;
use std::fmt::Write as _;

use crate::importer::postprocess::is_collapsible_ws;
use crate::model::{AssetId, Block, DropCapStyle, Inline, LayoutSpec, LiteraryNode, TextDirection};
use crate::typeset::script_fonts::{is_cursive_joining_char, is_rtl_script_char};

/// Returns the uppercased opening drop-cap letter of a chapter/node's first eligible paragraph,
/// matching the exact extraction logic used when rendering drop caps (`CI-6`).
pub fn chapter_opening_letter(node: &LiteraryNode) -> Option<String> {
    for block in &node.blocks {
        if let Block::Paragraph { content, .. } = block
            && let Some((ch, _)) = extract_drop_cap_tokens(content)
        {
            return Some(ch.to_string());
        }
    }
    None
}

use super::assets::PreparedAsset;
use super::inlines::{
    emit_inlines, escape_typst_markup, escape_typst_markup_no_wrap, escape_typst_string,
};

enum DropCapToken {
    Word { plain: String, markup: String },
    LineBreak,
}

pub(super) fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    override_cfg: Option<&crate::model::ChapterOverride>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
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

    let Some((initial_letter, tokens)) = extract_drop_cap_tokens(inlines) else {
        return false;
    };
    let word_count = tokens
        .iter()
        .filter(|t| matches!(t, DropCapToken::Word { .. }))
        .count();
    // Never break a cursive-joining initial letter (e.g. Arabic/Syriac) away from its word,
    // and never split an opening word whose script direction opposes the layout's `text_direction`
    // (e.g. an RTL Hebrew opening word in an LTR book, where placing the first logical letter on
    // the left edge would detach it to the visual end of the word).
    let dir_mismatch = match layout.text_direction {
        TextDirection::Ltr => is_rtl_script_char(initial_letter),
        TextDirection::Rtl => !is_rtl_script_char(initial_letter),
    };
    if is_cursive_joining_char(initial_letter) || dir_mismatch || word_count < 5 {
        return false;
    }

    let (cap_expr, lines, gap_mm) = if let Some(cfg) = cap_cfg {
        cfg
    } else {
        match &layout.drop_cap {
            DropCapStyle::None => return false,
            DropCapStyle::Typographic {
                font_family,
                lines,
                gap_mm,
            } => {
                let font = font_family.as_deref().unwrap_or(&layout.font_family);
                let lines = (*lines).clamp(2, 5);
                let cap_h = layout.leading_pt * f64::from(lines - 1) + layout.font_size_pt * 0.72;
                let cap_size = cap_h / 0.70;
                (
                    format!(
                        "text(font: \"{}\", size: {:.2}pt, top-edge: \"cap-height\", bottom-edge: \"baseline\")[{}]",
                        escape_typst_string(font),
                        cap_size,
                        escape_typst_markup(&initial_letter.to_string())
                    ),
                    lines,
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

    let _ = write!(
        out,
        "#quire-dropcap({cap_expr}, lines: {eff_lines}, gap: {gap_mm:.2}mm, ("
    );
    for token in &tokens {
        match token {
            DropCapToken::Word { plain, markup } => {
                let _ = write!(out, "(\"{}\", [{}]), ", escape_typst_string(plain), markup);
            }
            DropCapToken::LineBreak => {
                out.push_str("none, ");
            }
        }
    }
    out.push_str("))\n\n");
    true
}

/// Extracts the leading alphabetic drop-cap letter and preserves inline emphasis/strong
/// formatting, non-breaking spaces, and forced line breaks across every remaining token.
fn extract_drop_cap_tokens(inlines: &[Inline]) -> Option<(char, Vec<DropCapToken>)> {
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
                    if initial.is_none() {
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
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#super[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Subscript(s) => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#sub[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Ruby { base, annotation } => {
                    if initial.is_none() {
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
                    if initial.is_none() {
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
                        children, true, strong, initial, aborted, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::Strong(children) => {
                    walk(
                        children, em, true, initial, aborted, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::LineBreak => {
                    if initial.is_none() {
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
    initial.map(|ch| (ch, tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_drop_cap_uppercases_non_ascii_initials_and_preserves_multi_char_casing() {
        let (ch, _) = extract_drop_cap_tokens(&[Inline::Text("éclair across the hills".into())])
            .expect("accented initial extracted");
        assert_eq!(ch, 'É');

        let (ch_de, _) =
            extract_drop_cap_tokens(&[Inline::Text("über den Wolken".into())]).expect("umlaut");
        assert_eq!(ch_de, 'Ü');

        // Multi-char uppercase (ß -> SS) keeps original single scalar safely.
        let (ch_sz, _) = extract_drop_cap_tokens(&[Inline::Text("ßeta".into())]).expect("sharp s");
        assert_eq!(ch_sz, 'ß');
    }
}
