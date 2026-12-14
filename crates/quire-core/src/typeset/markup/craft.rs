//! Book-design styling shared by the chapter opener, running heads, and opening paragraph:
//! letter case, the accent ink, derived chapter labels, and the opening lead-in.

use std::collections::HashMap;

use crate::model::{
    ChapterLabelMode, ChapterLabelWord, LayoutSpec, LiteraryNode, NodeId, NodeKind, OpeningLeadIn,
    OpeningLeadInStyle, TextCase, Work, primary_lang_subtag,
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

/// ASCII digit for an Arabic-Indic, Eastern Arabic-Indic, or fullwidth digit, and normalized
/// Arabic bare alef for hamza/madda forms so `الفصل ١`, `الفصل الأول`, `الفصل الاول`, and `第１章`
/// all match cleanly.
fn normalize_chapter_char(c: char) -> char {
    match c {
        '\u{0660}'..='\u{0669}' => char::from(b'0' + (u32::from(c) - 0x0660) as u8),
        '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (u32::from(c) - 0x06F0) as u8),
        '\u{FF10}'..='\u{FF19}' => char::from(b'0' + (u32::from(c) - 0xFF10) as u8),
        'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
        _ => c,
    }
}

fn normalize_chapter_text(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(normalize_chapter_char)
        .collect()
}

fn cjk_numeral(n: usize) -> Option<String> {
    const DIGITS: [&str; 10] = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    match n {
        1..=9 => Some(DIGITS[n].to_string()),
        10 => Some("十".to_string()),
        11..=19 => Some(format!("十{}", DIGITS[n - 10])),
        20..=99 => {
            let tens = n / 10;
            let ones = n % 10;
            Some(format!("{}十{}", DIGITS[tens], DIGITS[ones]))
        }
        _ => None,
    }
}

fn english_spelled_forms(n: usize, out: &mut Vec<String>) {
    const ONES_C: [&str; 20] = [
        "",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const ONES_O: [&str; 20] = [
        "",
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "fourteenth",
        "fifteenth",
        "sixteenth",
        "seventeenth",
        "eighteenth",
        "nineteenth",
    ];
    const TENS_C: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    const TENS_O: [&str; 10] = [
        "",
        "",
        "twentieth",
        "thirtieth",
        "fortieth",
        "fiftieth",
        "sixtieth",
        "seventieth",
        "eightieth",
        "ninetieth",
    ];
    if n == 0 || n > 99 {
        return;
    }
    if n < 20 {
        out.push(ONES_C[n].to_string());
        out.push(ONES_O[n].to_string());
    } else {
        let t = n / 10;
        let o = n % 10;
        if o == 0 {
            out.push(TENS_C[t].to_string());
            out.push(TENS_O[t].to_string());
        } else {
            out.push(format!("{}-{}", TENS_C[t], ONES_C[o]));
            out.push(format!("{} {}", TENS_C[t], ONES_C[o]));
            out.push(format!("{}-{}", TENS_C[t], ONES_O[o]));
            out.push(format!("{} {}", TENS_C[t], ONES_O[o]));
        }
    }
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    out.push(format!("{n}{suffix}"));
}

fn push_small_table(table: &[&[&str]], n: usize, out: &mut Vec<String>) {
    if n >= 1
        && let Some(forms) = table.get(n - 1)
    {
        for &f in *forms {
            out.push(f.to_string());
        }
    }
}

/// Spelled-out cardinal and ordinal forms of `ordinal` (1..=99) for the book's language so titles
/// such as `Chapter One`, `Capítulo Um`, `Chapitre Premier`, `Kapitel Eins`, `الفصل الأول`, or
/// `第一章` suppress the duplicate chapter label line.
fn spelled_chapter_forms(lang: Option<&str>, ordinal: usize) -> Vec<String> {
    if ordinal == 0 || ordinal > 99 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match primary.as_str() {
        "" | "en" | "eng" => english_spelled_forms(ordinal, &mut out),
        "pt" | "por" => {
            const PT: &[&[&str]] = &[
                &["um", "uma", "primeiro", "primeira", "1º", "1°"],
                &["dois", "duas", "segundo", "segunda", "2º", "2°"],
                &["três", "tres", "terceiro", "terceira", "3º", "3°"],
                &["quatro", "quarto", "quarta", "4º", "4°"],
                &["cinco", "quinto", "quinta", "5º", "5°"],
                &["seis", "sexto", "sexta", "6º", "6°"],
                &["sete", "sétimo", "setimo", "sétima", "setima", "7º", "7°"],
                &["oito", "oitavo", "oitava", "8º", "8°"],
                &["nove", "nono", "nona", "9º", "9°"],
                &["dez", "décimo", "decimo", "décima", "decima", "10º", "10°"],
                &["onze", "décimo primeiro", "decimo primeiro"],
                &["doze", "décimo segundo", "decimo segundo"],
                &["treze", "décimo terceiro", "decimo terceiro"],
                &["catorze", "quatorze", "décimo quarto", "decimo quarto"],
                &["quinze", "décimo quinto", "decimo quinto"],
                &["dezesseis", "dezasseis", "décimo sexto", "decimo sexto"],
                &["dezessete", "dezassete", "décimo sétimo", "decimo setimo"],
                &["dezoito", "décimo oitavo", "decimo oitavo"],
                &["dezenove", "dezanove", "décimo nono", "decimo nono"],
                &["vinte", "vigésimo", "vigesimo"],
            ];
            push_small_table(PT, ordinal, &mut out);
        }
        "es" | "spa" => {
            const ES: &[&[&str]] = &[
                &["uno", "una", "primero", "primera", "primer", "1º", "1°"],
                &["dos", "segundo", "segunda", "2º", "2°"],
                &["tres", "tercero", "tercera", "tercer", "3º", "3°"],
                &["cuatro", "cuarto", "cuarta", "4º", "4°"],
                &["cinco", "quinto", "quinta", "5º", "5°"],
                &["seis", "sexto", "sexta", "6º", "6°"],
                &["siete", "séptimo", "septimo", "séptima", "septima"],
                &["ocho", "octavo", "octava"],
                &["nueve", "noveno", "novena"],
                &["diez", "décimo", "decimo", "décima", "decima"],
                &["once", "undécimo", "undecimo", "décimo primero"],
                &["doce", "duodécimo", "duodecimo", "décimo segundo"],
                &["trece", "decimotercero", "décimo tercero"],
                &["catorce", "decimocuarto", "décimo cuarto"],
                &["quince", "decimoquinto", "décimo quinto"],
                &["dieciséis", "dieciseis", "decimosexto"],
                &["diecisiete", "decimoséptimo", "decimoseptimo"],
                &["dieciocho", "decimoctavo"],
                &["diecinueve", "decimonoveno"],
                &["veinte", "vigésimo", "vigesimo"],
            ];
            push_small_table(ES, ordinal, &mut out);
        }
        "fr" | "fra" | "fre" => {
            const FR: &[&[&str]] = &[
                &["un", "une", "premier", "première", "premiere", "1er"],
                &["deux", "deuxième", "deuxieme", "second", "seconde", "2e"],
                &["trois", "troisième", "troisieme", "3e"],
                &["quatre", "quatrième", "quatrieme", "4e"],
                &["cinq", "cinquième", "cinquieme", "5e"],
                &["six", "sixième", "sixieme", "6e"],
                &["sept", "septième", "septieme", "7e"],
                &["huit", "huitième", "huitieme", "8e"],
                &["neuf", "neuvième", "neuvieme", "9e"],
                &["dix", "dixième", "dixieme", "10e"],
                &["onze", "onzième", "onzieme"],
                &["douze", "douzième", "douzieme"],
                &["treize", "treizième", "treizieme"],
                &["quatorze", "quatorzième", "quatorzieme"],
                &["quinze", "quinzième", "quinzieme"],
                &["seize", "seizième", "seizieme"],
                &["dix-sept", "dix-septième", "dix-septieme"],
                &["dix-huit", "dix-huitième", "dix-huitieme"],
                &["dix-neuf", "dix-neuvième", "dix-neuvieme"],
                &["vingt", "vingtième", "vingtieme"],
            ];
            push_small_table(FR, ordinal, &mut out);
        }
        "de" | "deu" | "ger" => {
            const DE: &[&[&str]] = &[
                &["eins", "ein", "erste", "erstes", "erster"],
                &["zwei", "zweite", "zweites", "zweiter"],
                &["drei", "dritte", "drittes", "dritter"],
                &["vier", "vierte", "viertes", "vierter"],
                &["fünf", "funf", "fünfte", "fünftes", "fünfter"],
                &["sechs", "sechste", "sechstes", "sechster"],
                &["sieben", "siebte", "siebtes", "siebente", "siebentes"],
                &["acht", "achte", "achtes", "achter"],
                &["neun", "neunte", "neuntes", "neunter"],
                &["zehn", "zehnte", "zehntes", "zehnter"],
                &["elf", "elfte", "elftes"],
                &["zwölf", "zwolf", "zwölfte", "zwölftes"],
                &["dreizehn", "dreizehnte", "dreizehntes"],
                &["vierzehn", "vierzehnte", "vierzehntes"],
                &["fünfzehn", "fünfzehnte", "fünfzehntes"],
                &["sechzehn", "sechzehnte", "sechzehntes"],
                &["siebzehn", "siebzehnte", "siebzehntes"],
                &["achtzehn", "achtzehnte", "achtzehntes"],
                &["neunzehn", "neunzehnte", "neunzehntes"],
                &["zwanzig", "zwanzigste", "zwanzigstes"],
            ];
            push_small_table(DE, ordinal, &mut out);
        }
        "it" | "ita" => {
            const IT: &[&[&str]] = &[
                &["uno", "una", "primo", "prima"],
                &["due", "secondo", "seconda"],
                &["tre", "terzo", "terza"],
                &["quattro", "quarto", "quarta"],
                &["cinque", "quinto", "quinta"],
                &["sei", "sesto", "sesta"],
                &["sette", "settimo", "settima"],
                &["otto", "ottavo", "ottava"],
                &["nove", "nono", "nona"],
                &["dieci", "decimo", "decima"],
                &["undici", "undicesimo"],
                &["dodici", "dodicesimo"],
                &["tredici", "tredicesimo"],
                &["quattordici", "quattordicesimo"],
                &["quindici", "quindicesimo"],
                &["sedici", "sedicesimo"],
                &["diciassette", "diciassettesimo"],
                &["diciotto", "diciottesimo"],
                &["diciannove", "diciannovesimo"],
                &["venti", "ventesimo"],
            ];
            push_small_table(IT, ordinal, &mut out);
        }
        "nl" | "nld" | "dut" => {
            const NL: &[&[&str]] = &[
                &["een", "één", "eerste"],
                &["twee", "tweede"],
                &["drie", "derde"],
                &["vier", "vierde"],
                &["vijf", "vijfde"],
                &["zes", "zesde"],
                &["zeven", "zevende"],
                &["acht", "achtste"],
                &["negen", "negende"],
                &["tien", "tiende"],
                &["elf", "elfde"],
                &["twaalf", "twaalfde"],
                &["dertien", "dertiende"],
                &["veertien", "veertiende"],
                &["vijftien", "vijftiende"],
                &["zestien", "zestiende"],
                &["zeventien", "zeventiende"],
                &["achttien", "achttiende"],
                &["negentien", "negentiende"],
                &["twintig", "twintigste"],
            ];
            push_small_table(NL, ordinal, &mut out);
        }
        "ar" | "ara" => {
            const AR: &[&[&str]] = &[
                &["الأول", "الأولى", "أول", "واحد"],
                &["الثاني", "الثانية", "ثاني", "اثنان"],
                &["الثالث", "الثالثة", "ثالث", "ثلاثة"],
                &["الرابع", "الرابعة", "رابع", "أربعة"],
                &["الخامس", "الخامسة", "خامس", "خمسة"],
                &["السادس", "السادسة", "سادس", "ستة"],
                &["السابع", "السابعة", "سابع", "سبعة"],
                &["الثامن", "الثامنة", "ثامن", "ثمانية"],
                &["التاسع", "التاسعة", "تاسع", "تسعة"],
                &["العاشر", "العاشرة", "عاشر", "عشرة"],
                &["الحادي عشر", "الحادية عشرة"],
                &["الثاني عشر", "الثانية عشرة"],
                &["الثالث عشر", "الثالثة عشرة"],
                &["الرابع عشر", "الرابعة عشرة"],
                &["الخامس عشر", "الخامسة عشرة"],
                &["السادس عشر", "السادسة عشرة"],
                &["السابع عشر", "السابعة عشرة"],
                &["الثامن عشر", "الثامنة عشرة"],
                &["التاسع عشر", "التاسعة عشرة"],
                &["العشرون", "العشرين"],
            ];
            push_small_table(AR, ordinal, &mut out);
        }
        "ru" | "rus" => {
            const RU: &[&[&str]] = &[
                &["первая", "первый", "один", "одна"],
                &["вторая", "второй", "два", "две"],
                &["третья", "третий", "три"],
                &["четвёртая", "четвертая", "четвёртый", "четвертый", "четыре"],
                &["пятая", "пятый", "пять"],
                &["шестая", "шестой", "шесть"],
                &["седьмая", "седьмой", "семь"],
                &["восьмая", "восьмой", "восемь"],
                &["девятая", "девятый", "девять"],
                &["десятая", "десятый", "десять"],
                &["одиннадцатая", "одиннадцатый"],
                &["двенадцатая", "двенадцатый"],
                &["тринадцатая", "тринадцатый"],
                &["четырнадцатая", "четырнадцатый"],
                &["пятнадцатая", "пятнадцатый"],
                &["шестнадцатая", "шестнадцатый"],
                &["семнадцатая", "семнадцатый"],
                &["восемнадцатая", "восемнадцатый"],
                &["девятнадцатая", "девятнадцатый"],
                &["двадцатая", "двадцатый"],
            ];
            push_small_table(RU, ordinal, &mut out);
        }
        "pl" | "pol" => {
            const PL: &[&[&str]] = &[
                &["pierwszy", "pierwsza", "jeden"],
                &["drugi", "druga", "dwa"],
                &["trzeci", "trzecia", "trzy"],
                &["czwarty", "czwarta", "cztery"],
                &["piąty", "piaty", "piąta", "pięć"],
                &["szósty", "szosty", "szósta", "sześć"],
                &["siódmy", "siodmy", "siódma", "siedem"],
                &["ósmy", "osmy", "ósma", "osiem"],
                &["dziewiąty", "dziewiaty", "dziewiąta", "dziewięć"],
                &["dziesiąty", "dziesiaty", "dziesiąta", "dziesięć"],
                &["jedenasty", "jedenasta"],
                &["dwunasty", "dwunasta"],
                &["trzynasty", "trzynasta"],
                &["czternasty", "czternasta"],
                &["piętnasty", "pietnasty"],
                &["szesnasty", "szesnasta"],
                &["siedemnasty", "siedemnasta"],
                &["osiemnasty", "osiemnasta"],
                &["dziewiętnasty", "dziewietnasty"],
                &["dwudziesty", "dwudziesta"],
            ];
            push_small_table(PL, ordinal, &mut out);
        }
        "he" | "heb" | "iw" => {
            const HE: &[&[&str]] = &[
                &["ראשון", "הראשון", "א", "א'"],
                &["שני", "השני", "ב", "ב'"],
                &["שלישי", "השלישי", "ג", "ג'"],
                &["רביעי", "הרביעי", "ד", "ד'"],
                &["חמישי", "החמישי", "ה", "ה'"],
                &["שישי", "השישי", "ו", "ו'"],
                &["שביעי", "השביעי", "ז", "ז'"],
                &["שמיני", "השמיני", "ח", "ח'"],
                &["תשיעי", "התשיעי", "ט", "ט'"],
                &["עשירי", "העשירי", "י", "י'"],
                &["יא", "י\"א"],
                &["יב", "י\"ב"],
                &["יג", "י\"ג"],
                &["יד", "י\"ד"],
                &["טו", "ט\"ו"],
                &["טז", "ט\"ז"],
                &["יז", "י\"ז"],
                &["יח", "י\"ח"],
                &["יט", "י\"ט"],
                &["כ", "כ'"],
            ];
            push_small_table(HE, ordinal, &mut out);
        }
        "ja" | "jpn" | "zh" | "zho" | "chi" => {
            if let Some(cjk) = cjk_numeral(ordinal) {
                out.push(cjk);
            }
        }
        "ko" | "kor" => {
            const KO: &[&[&str]] = &[
                &["일", "하나", "첫"],
                &["이", "둘"],
                &["삼", "셋"],
                &["사", "넷"],
                &["오", "다섯"],
                &["육", "여섯"],
                &["칠", "일곱"],
                &["팔", "여덟"],
                &["구", "아홉"],
                &["십", "열"],
                &["십일"],
                &["십이"],
                &["십삼"],
                &["십사"],
                &["십오"],
                &["십육"],
                &["십칠"],
                &["십팔"],
                &["십구"],
                &["이십"],
            ];
            push_small_table(KO, ordinal, &mut out);
        }
        _ => english_spelled_forms(ordinal, &mut out),
    }
    out
}

/// Whether a title already opens with this chapter's number: the label itself, the label word
/// (custom or localized) with the number in arabic, roman, or spelled-out form, or a bare number
/// set off by punctuation, as in `4. The Storm`. A bare numeral needs that punctuation, so a
/// title such as `I Was There` keeps its `I` label.
fn title_numbers_itself(
    label: &str,
    word: &ChapterLabelWord,
    lang: Option<&str>,
    ordinal: usize,
    title: &str,
) -> bool {
    let title = normalize_chapter_text(title);
    let roman = to_roman(ordinal).to_lowercase();
    let arabic = ordinal.to_string();
    let spelled = spelled_chapter_forms(lang, ordinal);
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
    let label = normalize_chapter_text(label);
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
            [&arabic, &roman]
                .into_iter()
                .chain(spelled.iter())
                .any(|n| {
                    let head = normalize_chapter_text(&w.label(n));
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

    #[test]
    fn title_numbers_itself_recognizes_spelled_out_chapter_numbers() {
        let labeled = LayoutSpec {
            chapter_label_mode: ChapterLabelMode::LabeledNumber,
            ..LayoutSpec::default()
        };
        for (lang, ordinal, title) in [
            (Some("en"), 1, "Chapter One"),
            (Some("en"), 1, "Chapter First: Dawn"),
            (Some("en"), 3, "Chapter 3rd"),
            (Some("en"), 21, "Chapter Twenty-One"),
            (Some("en"), 21, "Chapter Twenty One - Return"),
            (Some("pt-BR"), 1, "Capítulo Um"),
            (Some("pt-BR"), 1, "Capítulo Primeiro: A Partida"),
            (Some("es"), 2, "Capítulo Segundo"),
            (Some("fr"), 1, "Chapitre Premier"),
            (Some("fr"), 2, "Chapitre Deux"),
            (Some("de"), 1, "Kapitel Eins"),
            (Some("de"), 1, "Kapitel Erstes"),
            (Some("ar"), 1, "الفصل الأول"),
            (Some("ar"), 1, "الفصل الاول: البداية"),
            (Some("ar"), 2, "الفصل الثاني"),
            (Some("ja"), 1, "第一章 始まり"),
            (Some("zh"), 12, "第十二章"),
        ] {
            assert_eq!(
                chapter_label(&labeled, lang, ordinal, title),
                None,
                "spelled-out heading {title:?} ({lang:?} #{ordinal}) should suppress duplicate label"
            );
        }
        // Negative cases: mismatched ordinal, bare word without label word, or word prefix.
        for (lang, ordinal, title) in [
            (Some("en"), 1, "Chapter Two"),
            (Some("en"), 1, "One Flew Over"),
            (Some("en"), 1, "Chapter Onefold"),
            (Some("ar"), 1, "الفصل الثاني"),
            (Some("ja"), 1, "第二章"),
        ] {
            assert!(
                chapter_label(&labeled, lang, ordinal, title).is_some(),
                "title {title:?} ({lang:?} #{ordinal}) must keep its chapter label"
            );
        }
        let custom = LayoutSpec {
            chapter_label_text: Some("Book".into()),
            ..labeled
        };
        assert_eq!(chapter_label(&custom, Some("en"), 1, "Book One"), None);
    }
}
