//! Book-design styling shared by the chapter opener, running heads, and opening paragraph:
//! letter case, the accent ink, derived chapter labels, and the opening lead-in.

use std::collections::HashMap;

use crate::model::{
    ChapterLabelMode, ChapterLabelWord, LayoutSpec, LiteraryNode, NodeId, NodeKind, OpeningLeadIn,
    OpeningLeadInStyle, TextCase, Work,
};
use crate::typeset::fonts::FontRegistry;

/// Typst function the preamble defines when small capitals must be drawn from capitals because
/// the font has no `smcp` feature: lowercase runs print as capitals at a reduced size.
pub(super) const SMALL_CAPS_BINDING: &str = "quire-small-caps";

/// Size of a drawn small capital relative to a full capital.
const DRAWN_SMALL_CAP_EM: f64 = 0.78;

pub(super) fn small_caps_preamble() -> String {
    format!(
        "#let {SMALL_CAPS_BINDING}(body) = {{ show regex(\"\\\\p{{Ll}}+\"): it => text(size: {DRAWN_SMALL_CAP_EM}em, upper(it)); body }}\n"
    )
}

/// How small capitals print in one font: the font's own when it has them, drawn otherwise.
#[derive(Clone, Copy)]
pub(super) struct SmallCaps {
    pub(super) real: bool,
}

impl SmallCaps {
    pub(super) fn for_family(fonts: Option<&FontRegistry>, family: &str) -> Self {
        Self {
            real: fonts.is_some_and(|f| f.family_has_small_caps(family.trim())),
        }
    }

    fn function(self) -> &'static str {
        if self.real {
            "smallcaps"
        } else {
            SMALL_CAPS_BINDING
        }
    }
}

/// Typst code expression applying `case` to the content expression `body`.
pub(super) fn case_expr(case: TextCase, small_caps: SmallCaps, body: &str) -> String {
    match case {
        TextCase::AsWritten => body.to_string(),
        TextCase::Uppercase => format!("upper({body})"),
        TextCase::SmallCaps => format!("{}({body})", small_caps.function()),
    }
}

/// The accent as a Typst paint when `target` is enabled and a color is set.
pub(super) fn accent_paint(layout: &LayoutSpec, target: bool) -> Option<String> {
    if !target {
        return None;
    }
    layout.accent_color().map(|hex| format!("rgb(\"{hex}\")"))
}

/// `, fill: <accent>` for a `text(...)` argument list, or nothing.
pub(super) fn fill_arg(layout: &LayoutSpec, target: bool) -> String {
    accent_paint(layout, target)
        .map(|paint| format!(", fill: {paint}"))
        .unwrap_or_default()
}

/// A hairline stroke, in the accent when the rules target is enabled.
pub(super) fn rule_stroke(layout: &LayoutSpec, width_pt: f64) -> String {
    match accent_paint(layout, layout.accent_targets.rules) {
        Some(paint) => format!("{width_pt}pt + {paint}"),
        None => format!("{width_pt}pt"),
    }
}

fn to_roman(mut n: usize) -> String {
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    const NUMERALS: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

/// 1-based position of every `Chapter` node in the work's reading order. Front matter, back
/// matter, and containers are not counted, and the numbering runs across volumes so a split book
/// keeps counting.
pub(crate) fn chapter_ordinals(work: &Work) -> HashMap<NodeId, usize> {
    fn walk(nodes: &[LiteraryNode], next: &mut usize, out: &mut HashMap<NodeId, usize>) {
        for node in nodes {
            if node.kind == NodeKind::Chapter {
                *next += 1;
                out.insert(node.id, *next);
            }
            walk(&node.children, next, out);
        }
    }
    let mut out = HashMap::new();
    walk(&work.tree, &mut 0, &mut out);
    out
}

/// The label line printed above a chapter title, or `None` when labels are off or the title
/// already numbers itself (so `Chapter 4` or `IV. The Storm` never gains a second number).
pub(crate) fn chapter_label(
    layout: &LayoutSpec,
    lang: Option<&str>,
    ordinal: usize,
    display_title: &str,
) -> Option<String> {
    let word = layout
        .chapter_label_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || ChapterLabelWord::for_language(lang),
            ChapterLabelWord::custom,
        );
    let label = match layout.chapter_label_mode {
        ChapterLabelMode::None => return None,
        ChapterLabelMode::Number => ordinal.to_string(),
        ChapterLabelMode::Roman => to_roman(ordinal),
        ChapterLabelMode::LabeledNumber => word.label(&ordinal.to_string()),
        ChapterLabelMode::LabeledRoman => word.label(&to_roman(ordinal)),
    };
    (!title_numbers_itself(&label, &word, lang, ordinal, display_title)).then_some(label)
}

/// What may follow a numbering prefix for the title to count as numbering itself.
#[derive(Clone, Copy)]
enum Follow {
    /// Anything: a counter such as `第3章` closes the number itself.
    Any,
    /// Anything but a letter or digit, after a word-led head such as `Chapter 3`.
    NonAlphanumeric,
    /// Only punctuation (spaces allowed before it), after a bare numeral such as `4.`.
    Punctuation,
}

/// ASCII digit for an Arabic-Indic, Eastern Arabic-Indic, or fullwidth digit, so `الفصل ١` and
/// `第１章` read as numbered.
fn ascii_digit(c: char) -> char {
    let zero = match c {
        '\u{0660}'..='\u{0669}' => 0x0660,
        '\u{06F0}'..='\u{06F9}' => 0x06F0,
        '\u{FF10}'..='\u{FF19}' => 0xFF10,
        _ => return c,
    };
    char::from(b'0' + (u32::from(c) - zero) as u8)
}

/// Whether a title already opens with this chapter's number: the label itself, the label word
/// (custom or localized) with the number in either form, or a bare number set off by
/// punctuation, as in `4. The Storm`. A bare numeral needs that punctuation, so a title such as
/// `I Was There` keeps its `I` label.
fn title_numbers_itself(
    label: &str,
    word: &ChapterLabelWord,
    lang: Option<&str>,
    ordinal: usize,
    title: &str,
) -> bool {
    let title: String = title
        .trim()
        .to_lowercase()
        .chars()
        .map(ascii_digit)
        .collect();
    let roman = to_roman(ordinal).to_lowercase();
    let arabic = ordinal.to_string();
    let opens_with = |head: &str, follow: Follow| {
        title.strip_prefix(head).is_some_and(|rest| match follow {
            Follow::Any => true,
            Follow::NonAlphanumeric => rest.chars().next().is_none_or(|c| !c.is_alphanumeric()),
            Follow::Punctuation => {
                rest.is_empty()
                    || rest
                        .trim_start()
                        .starts_with(['.', ':', ')', '-', '\u{2013}', '\u{2014}'])
            }
        })
    };
    let label = label.trim().to_lowercase();
    let label_follow = if label.contains(char::is_whitespace) {
        Follow::NonAlphanumeric
    } else {
        Follow::Punctuation
    };
    let mut words = vec![word.clone(), ChapterLabelWord::for_language(lang)];
    words.dedup();
    opens_with(&label, label_follow)
        || words.iter().any(|w| {
            let follow = if w.after.is_empty() {
                Follow::NonAlphanumeric
            } else {
                Follow::Any
            };
            [&arabic, &roman].into_iter().any(|n| {
                let head = w.label(n).to_lowercase();
                opens_with(&head, follow)
            })
        })
        || opens_with(&arabic, Follow::Punctuation)
        || opens_with(&roman, Follow::Punctuation)
}

/// The Typst function applied to the opening lead-in words, when a lead-in is set.
pub(super) fn lead_in_function(layout: &LayoutSpec, small_caps: SmallCaps) -> Option<String> {
    if layout.opening_lead_in == OpeningLeadIn::None {
        return None;
    }
    Some(match layout.opening_lead_in_style {
        OpeningLeadInStyle::SmallCaps => small_caps.function().to_string(),
        OpeningLeadInStyle::Uppercase => "upper".to_string(),
        OpeningLeadInStyle::BoldUppercase => "x => strong(upper(x))".to_string(),
    })
}

/// How each chapter's opening paragraph is dressed, decided once per volume.
pub(super) struct Opening {
    /// Typst function applied to the lead-in words; `None` without a lead-in.
    pub(super) lead: Option<String>,
    /// Words the lead-in styles; `0` styles the whole first line.
    pub(super) lead_words: u8,
    /// Typst paint of a typographic drop cap, when the accent reaches it.
    pub(super) cap_fill: Option<String>,
    /// Typst font list of a typographic drop cap: its own family, then the body's, with the same
    /// fallbacks as the body so an initial neither covers never sets in whatever the host loaded.
    pub(super) cap_font: String,
}

impl Opening {
    pub(super) fn new(layout: &LayoutSpec, small_caps: SmallCaps, cap_font: String) -> Self {
        Self {
            lead: lead_in_function(layout, small_caps),
            lead_words: match layout.opening_lead_in {
                OpeningLeadIn::Words => layout.opening_lead_in_words,
                OpeningLeadIn::None | OpeningLeadIn::FirstLine => 0,
            },
            cap_fill: accent_paint(layout, layout.accent_targets.drop_cap),
            cap_font,
        }
    }

    /// `, lead: <fn>, lead-words: <n>` for the drop-cap and lead-in helpers.
    pub(super) fn lead_args(&self) -> String {
        self.lead
            .as_deref()
            .map(|f| format!(", lead: {f}, lead-words: {}", self.lead_words))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roman_numerals_cover_the_printable_range_and_fall_back_to_arabic() {
        for (n, roman) in [(1, "I"), (4, "IV"), (9, "IX"), (14, "XIV"), (40, "XL")] {
            assert_eq!(to_roman(n), roman);
        }
        assert_eq!(to_roman(1994), "MCMXCIV");
        assert_eq!(to_roman(3999), "MMMCMXCIX");
        assert_eq!(to_roman(4000), "4000");
    }

    #[test]
    fn chapter_label_word_follows_the_book_language_and_never_repeats_the_title() {
        let layout = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::LabeledNumber,
            ..LayoutSpec::default()
        };
        for (lang, label) in [
            (None, "Chapter 3"),
            (Some("en-GB"), "Chapter 3"),
            (Some("pt-BR"), "Capítulo 3"),
            (Some("es"), "Capítulo 3"),
            (Some("fr"), "Chapitre 3"),
            (Some("de"), "Kapitel 3"),
            (Some("it"), "Capitolo 3"),
            (Some("nl"), "Hoofdstuk 3"),
            (Some("ar"), "الفصل 3"),
            (Some("ru"), "Глава 3"),
            (Some("pl"), "Rozdział 3"),
            (Some("he"), "פרק 3"),
            (Some("ja"), "第3章"),
            (Some("zh-Hant"), "第3章"),
            (Some("ko"), "제3장"),
            (Some("tlh"), "Chapter 3"),
        ] {
            assert_eq!(
                chapter_label(&layout, lang, 3, "The Storm").as_deref(),
                Some(label),
                "{lang:?}"
            );
            let as_title = format!("  {}  ", label.to_uppercase());
            assert_eq!(chapter_label(&layout, lang, 3, &as_title), None, "{lang:?}");
        }
        let custom = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::LabeledRoman,
            chapter_label_text: Some(" Book ".into()),
            ..LayoutSpec::default()
        };
        assert_eq!(
            chapter_label(&custom, Some("fr"), 12, "x").as_deref(),
            Some("Book XII")
        );
        assert_eq!(
            chapter_label(&LayoutSpec::default(), None, 1, "x"),
            None,
            "labels are off by default"
        );
    }

    #[test]
    fn a_title_that_numbers_itself_drops_the_label_in_any_numeral_form() {
        let roman = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::LabeledRoman,
            ..LayoutSpec::default()
        };
        let bare = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::Roman,
            ..LayoutSpec::default()
        };
        for title in [
            "Chapter 4",
            "chapter iv",
            "Chapter IV: The Storm",
            "4. The Storm",
            "IV - Ice",
        ] {
            assert_eq!(chapter_label(&roman, None, 4, title), None, "{title}");
        }
        for title in ["The Storm", "Chapter 40", "4000 Leagues", "Chapters of Ice"] {
            assert!(chapter_label(&roman, None, 4, title).is_some(), "{title}");
        }
        assert_eq!(
            chapter_label(&bare, None, 1, "I Was There").as_deref(),
            Some("I")
        );
        assert_eq!(chapter_label(&bare, None, 1, "I. Arrival"), None);
        let custom = LayoutSpec {
            chapter_label_text: Some("Liber".into()),
            ..roman.clone()
        };
        assert_eq!(chapter_label(&custom, Some("pt"), 2, "Capítulo 2"), None);
        assert_eq!(chapter_label(&custom, Some("pt"), 2, "Liber II"), None);
    }

    #[test]
    fn a_title_numbered_in_native_digits_or_a_counter_drops_the_label() {
        let labeled = |mode| LayoutSpec {
            chapter_label_mode: mode,
            ..LayoutSpec::default()
        };
        let number = labeled(ChapterLabelMode::LabeledNumber);
        let roman = labeled(ChapterLabelMode::LabeledRoman);
        for (lang, title) in [
            ("ar", "الفصل 1: البداية"),
            ("ar", "الفصل ١"),
            ("it", "Capitolo 1 - L'inizio"),
            ("ja", "第1章 嵐"),
            ("ja", "第１章"),
            ("zh", "第1章風暴"),
            ("ko", "제1장"),
        ] {
            assert_eq!(
                chapter_label(&number, Some(lang), 1, title),
                None,
                "{title}"
            );
            assert_eq!(chapter_label(&roman, Some(lang), 1, title), None, "{title}");
        }
        assert_eq!(
            chapter_label(&roman, Some("ar"), 1, "البداية").as_deref(),
            Some("الفصل I"),
            "an Arabic book prints its own word, not CHAPTER"
        );
        assert!(chapter_label(&number, Some("ja"), 1, "第10章").is_some());
    }

    #[test]
    fn the_label_line_and_the_untitled_chapter_title_share_one_word_per_language() {
        use crate::model::work::localized_untitled_label;
        let layout = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::LabeledNumber,
            ..LayoutSpec::default()
        };
        for lang in [
            "en", "pt", "es", "fr", "de", "it", "nl", "ar", "ru", "pl", "he", "ja", "zh", "ko",
        ] {
            assert_eq!(
                chapter_label(&layout, Some(lang), 7, "x"),
                Some(localized_untitled_label(Some(lang), NodeKind::Chapter, 7)),
                "{lang}"
            );
            assert_eq!(
                ChapterLabelWord::for_language(Some(lang)).label("7"),
                localized_untitled_label(Some(lang), NodeKind::Chapter, 7),
                "{lang}"
            );
        }
    }
}
