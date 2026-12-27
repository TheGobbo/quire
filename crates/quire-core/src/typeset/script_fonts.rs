//! Script profiles: one table maps Unicode ranges and language tags to text direction, letter
//! connection, and fallback font candidates. Body font lists, volume fallback discovery, drop-cap
//! eligibility, and heading tracking all read it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ptr;

use crate::export::{CraftPreset, MAX_PRESET_JSON_BYTES, PresetDropCapSpec};
use crate::model::layout::BUNDLED_DEFAULT_FONT;
use crate::model::{
    AddedPage, Asset, AssetId, AssetStore, Block, Caption, ChapterLabelMode, ChapterNumbers,
    DropCapStyle, ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId, PhysicalBook, Project,
    ProjectSource, Work, primary_lang_subtag,
};
use crate::session::TypographyPatch;
use crate::structure::seams::{HostSeams, SeamDelta};
use crate::structure::{VolumeOpenings, volume_openings};

use super::fonts::FontRegistry;
use super::markup::{chapter_label, escape_typst_string, resolve_end_page_lines_for_work};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Hebrew,
    Arabic,
    Syriac,
    Thaana,
    Nko,
    Samaritan,
    Mandaic,
    Devanagari,
    Bengali,
    Gurmukhi,
    Thai,
    Tibetan,
    Hangul,
    Mongolian,
    Han,
    Kana,
    SylhetiNagri,
    HistoricRtl,
    HanifiRohingya,
    ArabicExtC,
    Sharada,
    Siddham,
    Modi,
    Nandinagari,
    RtlSupplementary,
    Adlam,
    HanPlane2,
    PrivateUse,
}

/// Regional preference among CJK font variants, read from the language tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CjkVariant {
    Sc,
    Tc,
    Hk,
    Jp,
    Kr,
}

struct ScriptProfile {
    script: Script,
    /// Inclusive code point ranges. No range overlaps a range of another profile.
    ranges: &'static [(u32, u32)],
    rtl: bool,
    /// Letters join each other (Arabic, Syriac, Mongolian, Adlam, Hanifi Rohingya) or hang from
    /// a shared headline (Devanagari, Bengali, Gurmukhi, Sylheti Nagri, Siddham, Sharada, Modi,
    /// Nandinagari). A detached drop cap or tracked heading breaks the word.
    connected: bool,
    /// Primary language subtags that select this profile for the body font list.
    lang_tags: &'static [&'static str],
    /// A letter of the script used to test whether a family covers it.
    sample: char,
    /// Fallback families in preference order.
    fonts: &'static [&'static str],
    /// Replaces `fonts` when the language tag selects a CJK regional variant.
    cjk_fonts: &'static [(CjkVariant, &'static [&'static str])],
}

impl ScriptProfile {
    fn fonts_for(&self, variant: Option<CjkVariant>) -> &'static [&'static str] {
        variant
            .and_then(|v| self.cjk_fonts.iter().find(|(cv, _)| *cv == v))
            .map_or(self.fonts, |&(_, fonts)| fonts)
    }
}

/// Families with broad CJK Extension B..F coverage. Standard Noto CJK faces cover the BMP and
/// only a handful of Plane 2 ideographs.
const HAN_PLANE_2_FONTS: &[&str] = &[
    "HanaMinB",
    "Hanazono Mincho B",
    "Plangothic P2",
    "BabelStone Han",
    "TW-Sung-Ext-B",
    "SimSun-ExtB",
    "MingLiU-ExtB",
    "PMingLiU-ExtB",
    "IPAmjMincho",
    "Jigmo2",
    "TH-Tshyn-P2",
    "TW-Kai-Ext-B",
];

const fn profile(script: Script, ranges: &'static [(u32, u32)], sample: char) -> ScriptProfile {
    ScriptProfile {
        script,
        ranges,
        rtl: false,
        connected: false,
        lang_tags: &[],
        sample,
        fonts: &[],
        cjk_fonts: &[],
    }
}

const fn rtl(mut p: ScriptProfile) -> ScriptProfile {
    p.rtl = true;
    p
}

const fn connected(mut p: ScriptProfile) -> ScriptProfile {
    p.connected = true;
    p
}

const fn langs(
    mut p: ScriptProfile,
    lang_tags: &'static [&'static str],
    fonts: &'static [&'static str],
) -> ScriptProfile {
    p.lang_tags = lang_tags;
    p.fonts = fonts;
    p
}

const SCRIPTS: &[ScriptProfile] = &[
    langs(
        rtl(profile(
            Script::Hebrew,
            &[(0x0590, 0x05FF), (0xFB1D, 0xFB4F)],
            'ש',
        )),
        &["he", "yi"],
        &[
            "Noto Serif Hebrew",
            "Noto Sans Hebrew",
            "New Peninim MT",
            "David",
        ],
    ),
    langs(
        connected(rtl(profile(
            Script::Arabic,
            &[
                (0x0600, 0x06FF),
                (0x0750, 0x077F),
                (0x0870, 0x08FF),
                (0xFB50, 0xFDFF),
                (0xFE70, 0xFEFF),
            ],
            'ب',
        ))),
        &["ar", "fa", "ur"],
        &[
            "Noto Naskh Arabic",
            "Noto Kufi Arabic",
            "Noto Sans Arabic",
            "Geeza Pro",
            "Arial",
            "Tahoma",
        ],
    ),
    connected(rtl(profile(
        Script::Syriac,
        &[(0x0700, 0x074F), (0x0860, 0x086F)],
        'ܐ',
    ))),
    rtl(profile(Script::Thaana, &[(0x0780, 0x07BF)], 'ހ')),
    connected(rtl(profile(Script::Nko, &[(0x07C0, 0x07FF)], 'ߊ'))),
    rtl(profile(Script::Samaritan, &[(0x0800, 0x083F)], 'ࠀ')),
    connected(rtl(profile(Script::Mandaic, &[(0x0840, 0x085F)], 'ࡀ'))),
    langs(
        connected(profile(
            Script::Devanagari,
            &[(0x0900, 0x097F), (0xA8E0, 0xA8FF), (0x11B00, 0x11B5F)],
            'क',
        )),
        &["hi", "mr", "sa", "ne", "nep"],
        &[
            "Noto Serif Devanagari",
            "Noto Sans Devanagari",
            "Nirmala UI",
        ],
    ),
    langs(
        connected(profile(Script::Bengali, &[(0x0980, 0x09FF)], 'ক')),
        &["bn"],
        &[
            "Noto Serif Bengali",
            "Noto Sans Bengali",
            "Kohinoor Bangla",
            "Nirmala UI",
        ],
    ),
    connected(profile(Script::Gurmukhi, &[(0x0A00, 0x0A7F)], 'ਕ')),
    langs(
        profile(Script::Thai, &[(0x0E00, 0x0E7F)], 'ก'),
        &["th"],
        &[
            "Noto Serif Thai",
            "Noto Looped Thai",
            "Noto Sans Thai",
            "Thonburi",
            "Leelawadee UI",
        ],
    ),
    profile(Script::Tibetan, &[(0x0F00, 0x0FFF)], 'ཀ'),
    langs(
        profile(
            Script::Hangul,
            &[(0x1100, 0x11FF), (0x3130, 0x318F), (0xAC00, 0xD7AF)],
            '한',
        ),
        &["ko"],
        &[
            "Noto Serif CJK KR",
            "Noto Sans CJK KR",
            "Apple SD Gothic Neo",
            "Malgun Gothic",
        ],
    ),
    connected(profile(
        Script::Mongolian,
        &[(0x1800, 0x18AF), (0x11660, 0x1167F)],
        'ᠠ',
    )),
    ScriptProfile {
        cjk_fonts: &[
            (
                CjkVariant::Sc,
                &[
                    "Noto Serif CJK SC",
                    "Noto Serif CJK TC",
                    "Noto Sans CJK SC",
                    "Noto Sans CJK TC",
                ],
            ),
            (
                CjkVariant::Tc,
                &[
                    "Noto Serif CJK TC",
                    "Noto Serif CJK HK",
                    "Noto Serif CJK SC",
                    "Noto Sans CJK TC",
                    "Noto Sans CJK SC",
                ],
            ),
            (
                CjkVariant::Hk,
                &[
                    "Noto Serif CJK HK",
                    "Noto Serif CJK TC",
                    "Noto Serif CJK SC",
                    "Noto Sans CJK HK",
                    "Noto Sans CJK TC",
                    "Noto Sans CJK SC",
                ],
            ),
            (
                CjkVariant::Jp,
                &[
                    "Noto Serif CJK JP",
                    "Noto Sans CJK JP",
                    "Noto Serif CJK SC",
                    "Hiragino Mincho ProN",
                    "Yu Mincho",
                ],
            ),
            (
                CjkVariant::Kr,
                &[
                    "Noto Serif CJK KR",
                    "Noto Sans CJK KR",
                    "Noto Serif CJK SC",
                    "Apple SD Gothic Neo",
                ],
            ),
        ],
        ..langs(
            profile(
                Script::Han,
                &[
                    (0x3000, 0x303F),
                    (0x3400, 0x4DBF),
                    (0x4E00, 0x9FFF),
                    (0xF900, 0xFAFF),
                ],
                '中',
            ),
            &["zh"],
            &[
                "Noto Serif CJK SC",
                "Noto Serif CJK JP",
                "Noto Serif CJK TC",
                "Noto Serif CJK KR",
                "Noto Sans CJK SC",
                "Noto Sans CJK JP",
            ],
        )
    },
    langs(
        profile(
            Script::Kana,
            &[(0x3040, 0x309F), (0x30A0, 0x30FF), (0x31F0, 0x31FF)],
            'あ',
        ),
        &["ja"],
        &[
            "Noto Serif CJK JP",
            "Noto Sans CJK JP",
            "Hiragino Mincho ProN",
            "Yu Mincho",
        ],
    ),
    connected(profile(Script::SylhetiNagri, &[(0xA800, 0xA82F)], 'ꠇ')),
    rtl(profile(
        Script::HistoricRtl,
        &[(0x10800, 0x10CFF), (0x10D40, 0x10EBF), (0x10F00, 0x10FFF)],
        '𐤀',
    )),
    connected(rtl(profile(
        Script::HanifiRohingya,
        &[(0x10D00, 0x10D3F)],
        '𐴀',
    ))),
    connected(rtl(profile(Script::ArabicExtC, &[(0x10EC0, 0x10EFF)], '𐻂'))),
    connected(profile(Script::Sharada, &[(0x11180, 0x111DF)], '𑆑')),
    connected(profile(Script::Siddham, &[(0x11580, 0x115FF)], '𑖎')),
    connected(profile(Script::Modi, &[(0x11600, 0x1165F)], '𑘎')),
    connected(profile(Script::Nandinagari, &[(0x119A0, 0x119FF)], '𑦮')),
    rtl(profile(
        Script::RtlSupplementary,
        &[(0x1E800, 0x1E8FF), (0x1E960, 0x1EFFF)],
        '𞠀',
    )),
    connected(rtl(profile(Script::Adlam, &[(0x1E900, 0x1E95F)], '𞤀'))),
    ScriptProfile {
        fonts: HAN_PLANE_2_FONTS,
        ..profile(Script::HanPlane2, &[(0x20000, 0x2FA1F)], '\u{20000}')
    },
    profile(
        Script::PrivateUse,
        &[(0xE000, 0xF8FF), (0xF0000, 0x10FFFF)],
        '\u{E000}',
    ),
];

const fn lowest_profiled_codepoint(table: &[ScriptProfile]) -> u32 {
    let mut lowest = u32::MAX;
    let mut i = 0;
    while i < table.len() {
        let ranges = table[i].ranges;
        let mut j = 0;
        while j < ranges.len() {
            if ranges[j].0 < lowest {
                lowest = ranges[j].0;
            }
            j += 1;
        }
        i += 1;
    }
    lowest
}

/// Latin, Greek, Cyrillic, and other code points below every profiled range skip the table scan.
const LOWEST_PROFILED_CP: u32 = lowest_profiled_codepoint(SCRIPTS);

fn script_and_range_for_char(ch: char) -> Option<(usize, usize)> {
    let cp = ch as u32;
    if cp < LOWEST_PROFILED_CP {
        return None;
    }
    SCRIPTS.iter().enumerate().find_map(|(si, p)| {
        p.ranges
            .iter()
            .position(|&(lo, hi)| (lo..=hi).contains(&cp))
            .map(|ri| (si, ri))
    })
}

fn script_for_char(ch: char) -> Option<&'static ScriptProfile> {
    script_and_range_for_char(ch).map(|(i, _)| &SCRIPTS[i])
}

fn script_for_lang(lang: &str) -> Option<&'static ScriptProfile> {
    let primary = primary_lang_subtag(lang);
    if primary.is_empty() {
        return None;
    }
    SCRIPTS
        .iter()
        .find(|p| p.lang_tags.contains(&primary.as_str()))
}

/// Resolves the CJK regional variant from a BCP 47 tag: Japanese and Korean by language,
/// Chinese by region or script subtag (`-HK`, `-TW`, `Hant`), defaulting to Simplified.
fn cjk_variant(lang: &str) -> Option<CjkVariant> {
    match script_for_lang(lang)?.script {
        Script::Kana => Some(CjkVariant::Jp),
        Script::Hangul => Some(CjkVariant::Kr),
        Script::Han => {
            let lower = lang.to_ascii_lowercase();
            if lower.contains("-hk") || lower.contains("_hk") {
                Some(CjkVariant::Hk)
            } else if lower.contains("hant") || lower.contains("-tw") || lower.contains("_tw") {
                Some(CjkVariant::Tc)
            } else {
                Some(CjkVariant::Sc)
            }
        }
        _ => None,
    }
}

pub(super) fn is_rtl_script_char(ch: char) -> bool {
    script_for_char(ch).is_some_and(|p| p.rtl)
}

/// Returns `true` for letters of a connected script: cursive joining (Arabic, Syriac, NKo,
/// Mandaic, Mongolian, Adlam, Hanifi Rohingya) or a shared headline (Devanagari, Bengali,
/// Gurmukhi, Sylheti Nagri, Siddham, Modi, Sharada, Nandinagari).
pub(super) fn is_cursive_joining_char(ch: char) -> bool {
    script_for_char(ch).is_some_and(|p| p.connected)
}

/// Representative code points across Unicode Plane 2 (CJK Unified Ideographs Extension B, U+20000..=U+2A6DF).
/// Both must be present so standard BMP CJK fonts with a handful of Jōyō Ext-B glyphs (e.g. U+20B9F)
/// are not mistaken for full Ext-B coverage fonts.
pub(super) const CJK_EXT_B_SAMPLES: [char; 2] = ['\u{20000}', '\u{2A000}'];

/// Stop sampling once this many distinct Plane 2 characters have been seen.
const CJK_EXT_B_SAMPLE_COUNT: usize = 16;

fn collect_cjk_ext_b_from_str(s: &str, out: &mut Vec<char>) {
    for c in s.chars() {
        if matches!(c as u32, 0x20000..=0x2FA1F) && !out.contains(&c) {
            out.push(c);
            if out.len() >= CJK_EXT_B_SAMPLE_COUNT {
                return;
            }
        }
    }
}

fn collect_cjk_ext_b_from_inlines(inlines: &[Inline], out: &mut Vec<char>) {
    for inline in inlines {
        if out.len() >= CJK_EXT_B_SAMPLE_COUNT {
            return;
        }
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                collect_cjk_ext_b_from_str(s, out);
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Footnote(inner) => {
                collect_cjk_ext_b_from_inlines(inner, out);
            }
            Inline::Ruby { base, annotation } => {
                collect_cjk_ext_b_from_str(base, out);
                collect_cjk_ext_b_from_str(annotation, out);
            }
            Inline::LineBreak => {}
        }
    }
}

fn collect_cjk_ext_b_from_blocks(blocks: &[Block], out: &mut Vec<char>) {
    for block in blocks {
        if out.len() >= CJK_EXT_B_SAMPLE_COUNT {
            return;
        }
        match block {
            Block::Paragraph {
                content: inlines, ..
            }
            | Block::Heading {
                content: inlines, ..
            }
            | Block::Preformatted {
                content: inlines, ..
            } => {
                collect_cjk_ext_b_from_inlines(inlines, out);
            }
            Block::BlockQuote(inner) => collect_cjk_ext_b_from_blocks(inner, out),
            Block::List { items, .. } => {
                for it in items {
                    collect_cjk_ext_b_from_inlines(it, out);
                }
            }
            Block::Table { headers, rows } => {
                for h in headers {
                    collect_cjk_ext_b_from_inlines(h, out);
                }
                for r in rows {
                    for c in r {
                        collect_cjk_ext_b_from_inlines(c, out);
                    }
                }
            }
            Block::Image { caption, .. } => {
                if let Some(c) = caption {
                    collect_cjk_ext_b_from_str(c, out);
                }
            }
            Block::SceneBreak => {}
        }
    }
}

pub(crate) fn collect_cjk_ext_b_chars(nodes: &[&LiteraryNode]) -> Vec<char> {
    ext_b_samples(nodes, None)
}

fn ext_b_samples(nodes: &[&LiteraryNode], history: Option<&FontScanSummary<'_>>) -> Vec<char> {
    let mut out = Vec::new();
    for source in nodes.iter().flat_map(|n| match history {
        Some(summary) if summary.raw_ext_b.contains(&n.id) => summary.sources_of(n.id).to_vec(),
        Some(_) => Vec::new(),
        None => vec![*n],
    }) {
        collect_cjk_ext_b_from_str(&source.title, &mut out);
        collect_cjk_ext_b_from_blocks(&source.blocks, &mut out);
        if out.len() >= CJK_EXT_B_SAMPLE_COUNT {
            break;
        }
    }
    out
}

pub(super) fn build_font_list_expr_with_extras(
    primaries: &[&str],
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
    extra_fallbacks: &[String],
) -> String {
    let mut families = resolve_font_list_families(primaries, effective_lang, fonts, ext_b_chars);
    for extra in extra_fallbacks {
        if !families.iter().any(|f| f.eq_ignore_ascii_case(extra)) {
            families.push(extra.clone());
        }
    }
    format_font_list_expr(&families, primaries)
}

#[cfg(test)]
pub(super) fn build_font_list_expr(
    primary: &str,
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    let families = resolve_font_list_families(&[primary], effective_lang, fonts, ext_b_chars);
    format_font_list_expr(&families, &[primary])
}

fn format_font_list_expr(families: &[String], primaries: &[&str]) -> String {
    if families.len() <= 1 {
        let sole = families
            .first()
            .map(String::as_str)
            .or_else(|| primaries.first().map(|s| s.trim()))
            .unwrap_or("");
        format!("\"{}\"", escape_typst_string(sole))
    } else {
        let joined: Vec<String> = families
            .iter()
            .map(|f| format!("\"{}\"", escape_typst_string(f)))
            .collect();
        format!("({})", joined.join(", "))
    }
}

/// Minimum distinct uncovered code-point misses permitted per category (profiled vs unprofiled)
/// even on large system font registries.
pub(crate) const MAX_FALLBACK_SCAN_UNCOVERED_CHARS: usize = 256;

/// Total face-coverage probes permitted across fallback misses in one volume scan.
/// Keeps 1,000+-face native registries bounded to a few milliseconds while allowing small
/// user/archive registries to probe thousands of distinct uncovered code points without starving
/// late chapters or rare script blocks.
const MAX_FALLBACK_FACE_PROBES: usize = 524_288;

/// Minimum unsuccessful fallback probes permitted per Unicode script/block sub-bucket even on
/// 1,000+-face registries.
const MAX_FALLBACK_MISSES_PER_SCRIPT_BUCKET: u16 = 4;

/// Groups a code point for the per-bucket miss cap by `(script_idx, range_idx)` (or else its
/// 128-code-point block) so misses in rare sub-blocks (e.g. Han Ext-A, CJK punctuation, or BMP
/// Private Use) never starve fallback discovery for BMP Han, Hiragana, Katakana, or Plane 15/16.
fn fallback_script_bucket(ch: char, variant: Option<CjkVariant>) -> (u32, &'static [&'static str]) {
    match script_and_range_for_char(ch) {
        Some((si, ri)) => (
            ((si as u32) << 8) | (ri as u32),
            SCRIPTS[si].fonts_for(variant),
        ),
        None => (0x8000_0000 | ((ch as u32) >> 7), &[]),
    }
}

/// Shaping, variation and direction controls need no standalone glyph. Keep their
/// base characters and ordinary combining marks in both coverage checks.
pub(crate) fn is_ignorable_glyph_char(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '\u{00AD}' | '\u{034F}' | '\u{061C}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{E0020}'..='\u{E007F}'
                | '\u{E0100}'..='\u{E01EF}'
        )
}

/// Archive selection and active font tracking run before artwork preparation.
pub(crate) enum SceneArtwork<'a> {
    Project(&'a AssetStore),
    History(
        &'a HashMap<&'a AssetId, &'a Asset>,
        &'a HashMap<&'a AssetId, &'a Asset>,
    ),
    Repaired(&'a AssetStore, &'a HashSet<&'a AssetId>),
    Prepared(&'a HashMap<AssetId, super::PreparedAsset>),
}

/// Resolve display titles and container paths once for all volumes in a project.
pub(crate) struct FontScanText<'a> {
    work: &'a Work,
    titles: &'a HashMap<NodeId, String>,
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    artwork: SceneArtwork<'a>,
    emit_dividers: bool,
    ancestors: HashMap<NodeId, Vec<(NodeId, &'a str)>>,
    container_ids: HashSet<NodeId>,
    numbers: &'a ChapterNumbers,
    extra_text: &'a [&'a str],
}

impl<'a> FontScanText<'a> {
    pub(crate) fn new(
        work: &'a Work,
        titles: &'a HashMap<NodeId, String>,
        image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
        dividers: bool,
        artwork: SceneArtwork<'a>,
        numbers: &'a ChapterNumbers,
    ) -> Self {
        let index = work.resolved_container_index(titles);
        Self {
            work,
            titles,
            image_overrides,
            artwork,
            emit_dividers: dividers,
            ancestors: index.ancestors,
            container_ids: index.containers,
            numbers,
            extra_text: &[],
        }
    }

    pub(crate) fn with_extra_text(mut self, extra_text: &'a [&'a str]) -> Self {
        self.extra_text = extra_text;
        self
    }

    pub(super) fn prints_scene_artwork(&self, layout: &LayoutSpec) -> bool {
        layout
            .scene_break_asset
            .as_ref()
            .is_some_and(|id| match self.artwork {
                SceneArtwork::Prepared(assets) => assets.contains_key(id),
                SceneArtwork::History(book, custom) => book
                    .get(id)
                    .or_else(|| custom.get(id))
                    .is_some_and(|asset| asset.cached_intrinsic_dims().is_ok()),
                SceneArtwork::Repaired(_, ids) if ids.contains(id) => true,
                SceneArtwork::Project(custom) | SceneArtwork::Repaired(custom, _) => self
                    .work
                    .assets
                    .get(id)
                    .or_else(|| custom.get(id))
                    .is_some_and(|asset| asset.cached_intrinsic_dims().is_ok()),
            })
    }

    pub(super) fn title<'t>(&'t self, node: &'t LiteraryNode) -> &'t str {
        self.titles
            .get(&node.id)
            .map_or(&node.title, String::as_str)
    }

    // Only the outer two levels print as dividers. A container with its own
    // introduction opens that divider instead of a numbered chapter.
    pub(super) fn dividers(&self, id: NodeId) -> &[(NodeId, &'a str)] {
        self.ancestors
            .get(&id)
            .map_or(&[], |path| &path[..path.len().min(2)])
    }

    /// The openings of a volume of `nodes`. `None` without divider pages.
    pub(super) fn volume_openings(
        &self,
        nodes: &[&LiteraryNode],
        continued_containers: &BTreeSet<NodeId>,
    ) -> Option<VolumeOpenings> {
        self.emit_dividers
            .then(|| volume_openings(nodes, &self.ancestors, continued_containers))
    }

    pub(super) fn opens_divider(&self, node: &LiteraryNode) -> bool {
        self.container_ids.contains(&node.id) && self.dividers(node.id).len() < 2
    }

    /// The innermost ancestor Part title printed on a chapter's recto running head under
    /// `PartAndChapter`, or `None` when running heads are off, the mode does not include parts,
    /// or `node` is itself a Part introduction (which suppresses chapter running heads).
    pub(super) fn running_head_part_title(
        &self,
        layout: &LayoutSpec,
        node: &LiteraryNode,
    ) -> Option<(NodeId, &'a str)> {
        if !layout.running_headers
            || layout.running_head_recto != crate::model::RunningHeadRecto::PartAndChapter
            || self.opens_divider(node)
        {
            return None;
        }
        self.dividers(node.id).last().copied()
    }

    pub(super) fn chapter_label(&self, layout: &LayoutSpec, node: &LiteraryNode) -> Option<String> {
        if layout.chapter_label_mode == ChapterLabelMode::None || self.opens_divider(node) {
            return None;
        }
        chapter_label(
            layout,
            self.work.language_for(layout),
            self.numbers.get(node.id)?,
            self.title(node),
        )
    }
}

/// A language preference can put a font on the stack even if the book never
/// needs it. Only carry that file across devices when it supplies a character.
pub(crate) fn volume_archive_fallbacks(
    text: &FontScanText<'_>,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    fonts: &FontRegistry,
    summary: Option<&FontScanSummary<'_>>,
) -> Vec<String> {
    let base = resolve_font_list_families(
        &[book.layout.font_family.trim()],
        text.work.language_for(&book.layout),
        Some(fonts),
        &ext_b_samples(nodes, summary),
    );
    scan_volume_fallbacks(text, book, nodes, fonts, &base, true)
}

/// Scans all rendered text in a physical volume for characters missing from `base_families`
/// and resolves the loaded fallback font families Typst needs to render those scripts.
pub(crate) fn collect_volume_fallback_families(
    text: &FontScanText<'_>,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    fonts: &FontRegistry,
    base_families: &[String],
) -> Vec<String> {
    scan_volume_fallbacks(text, book, nodes, fonts, base_families, false)
}

fn scan_volume_fallbacks(
    text: &FontScanText<'_>,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    fonts: &FontRegistry,
    base_families: &[String],
    include_used_base_fallbacks: bool,
) -> Vec<String> {
    let work = text.work;
    let variant = work.language_for(&book.layout).and_then(cjk_variant);
    fn add_covered_family(
        fonts: &FontRegistry,
        fam_lower: &str,
        covered_faces: &mut Vec<usize>,
        covered_face_keys: &mut HashSet<(usize, u32)>,
    ) {
        if let Some(indices) = fonts.family_face_indices_lower(fam_lower) {
            for &idx in indices {
                if let Some(font) = fonts.fonts().get(idx) {
                    let key = (font.data().as_ptr() as usize, font.index());
                    if covered_face_keys.insert(key) {
                        covered_faces.push(idx);
                    }
                }
            }
        }
    }

    let mut covered_lower: HashSet<String> = HashSet::with_capacity(base_families.len() + 4);
    let mut covered_faces: Vec<usize> = Vec::new();
    let mut covered_face_keys: HashSet<(usize, u32)> = HashSet::new();
    for fam in base_families {
        let lower = fam.to_lowercase();
        if covered_lower.insert(lower.clone()) {
            add_covered_family(fonts, &lower, &mut covered_faces, &mut covered_face_keys);
        }
    }

    // Count distinct faces whose family is not yet covered. If every loaded family is already
    // covered, no fallback family can be discovered and we can skip scanning immediately.
    let mut remaining_families: HashSet<String> = HashSet::new();
    let mut remaining_face_count: usize = 0;
    let mut seen_remaining_keys: HashSet<(usize, u32)> = HashSet::new();
    for font in fonts.fonts() {
        let key = (font.data().as_ptr() as usize, font.index());
        if covered_face_keys.contains(&key) || !seen_remaining_keys.insert(key) {
            continue;
        }
        let fam_lower = font.info().family.to_lowercase();
        if covered_lower.contains(&fam_lower) {
            continue;
        }
        remaining_families.insert(fam_lower);
        remaining_face_count += 1;
    }
    if include_used_base_fallbacks {
        for family in base_families {
            if !family.eq_ignore_ascii_case(book.layout.font_family.trim())
                && !family.eq_ignore_ascii_case(bundled_default_family())
            {
                remaining_families.insert(family.to_lowercase());
            }
        }
    }
    if remaining_families.is_empty() {
        return Vec::new();
    }

    let face_divisor = fonts.fonts().len().max(remaining_face_count).max(1);
    let max_misses_per_kind =
        (MAX_FALLBACK_FACE_PROBES / face_divisor).max(MAX_FALLBACK_SCAN_UNCOVERED_CHARS);
    let max_bucket_misses = ((MAX_FALLBACK_FACE_PROBES / face_divisor.saturating_mul(16))
        .clamp(MAX_FALLBACK_MISSES_PER_SCRIPT_BUCKET as usize, 256))
        as u16;

    let mut extras: Vec<String> = Vec::new();
    let mut seen = SeenGlyphs::default();
    let mut profiled_misses: usize = 0;
    let mut unprofiled_misses: usize = 0;
    let mut bucket_misses: HashMap<u32, u16> = HashMap::new();
    let mut missing_candidates: HashSet<&'static str> = HashSet::new();
    let mut last_hit_face: Option<usize> = None;

    let mut scan_families = |s: &str, extras: &mut Vec<String>| {
        if remaining_families.is_empty()
            || (profiled_misses >= max_misses_per_kind && unprofiled_misses >= max_misses_per_kind)
        {
            return;
        }
        for ch in s.chars() {
            if !seen.insert(ch) {
                continue;
            }
            let cp = ch as u32;
            if let Some(hit_idx) = last_hit_face
                && fonts.face_has_codepoint(hit_idx, cp)
            {
                continue;
            }
            if let Some(&hit_idx) = covered_faces
                .iter()
                .find(|&&idx| fonts.face_has_codepoint(idx, cp))
            {
                if include_used_base_fallbacks {
                    // Respect stack order even when a later face also covers this character.
                    let family = &fonts.fonts()[hit_idx].info().family;
                    if remaining_families.remove(&family.to_lowercase()) {
                        extras.push(family.to_string());
                        if remaining_families.is_empty() {
                            break;
                        }
                    }
                } else {
                    last_hit_face = Some(hit_idx);
                }
                continue;
            }
            let (raw_bucket, candidates) = fallback_script_bucket(ch, variant);
            let is_profiled = (raw_bucket & 0x8000_0000) == 0;
            // Separate alphanumeric letters/digits from punctuation/unassigned marks inside each
            // bucket so a run of missing marks never starves real letters in the same script.
            let bucket_key = (raw_bucket & 0x7FFF_FFFF).wrapping_shl(1)
                | u32::from(ch.is_alphanumeric())
                | (raw_bucket & 0x8000_0000);
            let kind_exhausted = if is_profiled {
                profiled_misses >= max_misses_per_kind
            } else {
                unprofiled_misses >= max_misses_per_kind
            };
            let bucket_exhausted =
                bucket_misses.get(&bucket_key).copied().unwrap_or(0) >= max_bucket_misses;

            // Curated script candidates are O(1) hash lookups and always run for profiled scripts.
            let mut found: Option<String> = None;
            for &cand in candidates {
                if missing_candidates.contains(cand) {
                    continue;
                }
                let cand_lower = cand.to_lowercase();
                let Some(indices) = fonts.family_face_indices_lower(&cand_lower) else {
                    missing_candidates.insert(cand);
                    continue;
                };
                if !covered_lower.contains(&cand_lower)
                    && indices.iter().any(|&idx| fonts.face_has_codepoint(idx, cp))
                {
                    found = Some(cand.to_string());
                    break;
                }
            }
            if found.is_none() {
                if kind_exhausted || bucket_exhausted {
                    continue;
                }
                found = fonts.find_family_for_codepoint_excluding_lower(cp, &covered_lower);
            }
            if let Some(fam) = found {
                let fam_lower = fam.to_lowercase();
                if covered_lower.insert(fam_lower.clone()) {
                    add_covered_family(
                        fonts,
                        &fam_lower,
                        &mut covered_faces,
                        &mut covered_face_keys,
                    );
                    remaining_families.remove(&fam_lower);
                    extras.push(fam);
                    if remaining_families.is_empty() {
                        break;
                    }
                }
            } else {
                if is_profiled {
                    profiled_misses += 1;
                } else {
                    unprofiled_misses += 1;
                }
                *bucket_misses.entry(bucket_key).or_insert(0) += 1;
                if profiled_misses >= max_misses_per_kind
                    && unprofiled_misses >= max_misses_per_kind
                {
                    break;
                }
            }
        }
    };

    let mut scan_str = |s: &str| scan_families(s, &mut extras);
    for &extra in text.extra_text {
        scan_str(extra);
    }
    scan_str(&book.title);
    if let Some(ref sub) = book.subtitle {
        scan_str(sub);
    }
    if let Some(ref auth) = book.author_line {
        scan_str(auth);
    }
    scan_str(&work.metadata.title);
    for a in &work.metadata.authors {
        scan_str(a);
    }
    if book.toc.enabled {
        scan_str(book.toc.effective_title(work.language_for(&book.layout)));
    }
    if book.layout.include_end_page {
        let end_lines = resolve_end_page_lines_for_work(work, book);
        scan_str(&end_lines.title);
        if let Some(ref s) = end_lines.subtitle {
            scan_str(s);
        }
    }
    for page in &book.layout.added_pages {
        if !page.enabled {
            continue;
        }
        scan_str(&page.name);
        if let Some(ref h) = page.heading {
            scan_str(h);
        }
        if let Some(ref t) = page.text {
            scan_str(t);
        }
        if let Some(ref s) = page.source {
            scan_str(s);
        }
    }

    let mut seen_dividers = HashSet::new();
    let mut uses_scene_break = false;
    for node in nodes {
        if text.emit_dividers {
            for (anc_id, title) in text.dividers(node.id) {
                if seen_dividers.insert(*anc_id) {
                    scan_str(title);
                }
            }
        } else if let Some((anc_id, title)) = text.running_head_part_title(&book.layout, node)
            && seen_dividers.insert(anc_id)
        {
            scan_str(title);
        }
        if text.emit_dividers || !text.opens_divider(node) {
            scan_str(text.title(node));
        }
        if let Some(label) = text.chapter_label(&book.layout, node) {
            scan_str(&label);
        }
        uses_scene_break |= scan_node_blocks(node, text.image_overrides, &mut scan_str).0;
    }

    if uses_scene_break {
        // Consult the shared image cache only if the glyph would add a font.
        let before = extras.len();
        scan_families(&book.layout.scene_break_glyph, &mut extras);
        if extras.len() > before && text.prints_scene_artwork(&book.layout) {
            extras.truncate(before);
        }
    }
    extras
}

#[derive(Default)]
struct SeenGlyphs {
    ascii: [u64; 2],
    other: HashSet<char>,
}

impl SeenGlyphs {
    fn insert(&mut self, ch: char) -> bool {
        if is_ignorable_glyph_char(ch) {
            return false;
        }
        if !ch.is_ascii() {
            return self.other.insert(ch);
        }
        let word = &mut self.ascii[(ch as usize) >> 6];
        let bit = 1u64 << (ch as u32 & 63);
        let fresh = *word & bit == 0;
        *word |= bit;
        fresh
    }
}

/// Distinct printable glyphs are enough to replay an ordered fallback scan.
/// Keep source references for raw Extension B sampling (including Ruby and
/// hidden captions) and for illustrated nodes when caption overrides change.
///
/// A projected node normally comes from one source node. Restoring a merge folds
/// each guest's sources and the seam's blocks into its host. Restoring a split
/// gives the host and each guest the joined sources, a superset of either side's
/// glyphs, until another entry restores their own text. A guest can print where
/// its host does not, so keeping a fallback font too long is the safe error.
#[derive(Default)]
pub(crate) struct FontScanSummary<'a> {
    sources: HashMap<NodeId, Vec<&'a LiteraryNode>>,
    seam_blocks: HashMap<NodeId, Vec<Block>>,
    raw_ext_b: HashSet<NodeId>,
    illustrated: HashSet<NodeId>,
}

impl<'a> FontScanSummary<'a> {
    pub(crate) fn outline(
        &mut self,
        nodes: &'a [LiteraryNode],
        overrides: &BTreeMap<AssetId, ImageSpec>,
    ) -> Vec<LiteraryNode> {
        nodes
            .iter()
            .map(|node| self.summarize(node, overrides))
            .collect()
    }

    fn summarize(
        &mut self,
        node: &'a LiteraryNode,
        overrides: &BTreeMap<AssetId, ImageSpec>,
    ) -> LiteraryNode {
        self.sources.insert(node.id, vec![node]);
        self.seam_blocks.remove(&node.id);
        LiteraryNode {
            id: node.id,
            kind: node.kind,
            title: node.title.clone(),
            blocks: self.blocks(node.id, overrides),
            children: self.outline(&node.children, overrides),
        }
    }

    fn sources_of(&self, id: NodeId) -> &[&'a LiteraryNode] {
        self.sources.get(&id).map_or(&[], Vec::as_slice)
    }

    fn blocks(&mut self, id: NodeId, overrides: &BTreeMap<AssetId, ImageSpec>) -> Vec<Block> {
        let sources = self.sources.get(&id).map_or(&[][..], Vec::as_slice);
        let raw_ext_b = !collect_cjk_ext_b_chars(sources).is_empty();
        set_membership(&mut self.raw_ext_b, id, raw_ext_b);
        let mut seen = SeenGlyphs::default();
        let mut text = String::new();
        let (mut scene, mut images) = (false, false);
        for source in sources {
            let (s, i) = scan_node_blocks(source, overrides, &mut |run| {
                text.extend(run.chars().filter(|&ch| seen.insert(ch)));
            });
            scene |= s;
            images |= i;
        }
        let filled = sources.iter().any(|source| !source.blocks.is_empty());
        set_membership(&mut self.illustrated, id, images);
        let mut blocks = Vec::new();
        // Even a block with no printable glyphs makes its container a chapter.
        if filled {
            blocks.push(Block::paragraph(vec![Inline::Text(text)]));
        }
        if scene {
            blocks.push(Block::SceneBreak);
        }
        if let Some(seam) = self.seam_blocks.get(&id) {
            blocks.extend(seam.iter().cloned());
        }
        blocks
    }

    pub(crate) fn update(
        &mut self,
        nodes: &mut [LiteraryNode],
        changed: &HashMap<NodeId, &'a LiteraryNode>,
        overrides: &BTreeMap<AssetId, ImageSpec>,
        captions_changed: bool,
    ) {
        for node in nodes {
            if let Some(source) = changed.get(&node.id) {
                *node = self.summarize(source, overrides);
                continue;
            }
            if captions_changed && self.illustrated.contains(&node.id) {
                node.blocks = self.blocks(node.id, overrides);
            }
            self.update(&mut node.children, changed, overrides, captions_changed);
        }
    }

    /// Restores a split in the projection: retitles each host and opens its guests after it.
    pub(crate) fn split_seams(&mut self, nodes: &mut Vec<LiteraryNode>, delta: &SeamDelta) {
        let hosts: HashMap<NodeId, &HostSeams> = delta.hosts.iter().map(|h| (h.host, h)).collect();
        self.split_in(nodes, &hosts);
    }

    fn split_in(&mut self, siblings: &mut Vec<LiteraryNode>, hosts: &HashMap<NodeId, &HostSeams>) {
        if siblings.iter().any(|n| hosts.contains_key(&n.id)) {
            for mut node in std::mem::take(siblings) {
                let Some(host) = hosts.get(&node.id) else {
                    siblings.push(node);
                    continue;
                };
                if let Some(retitle) = &host.retitle {
                    node.title.clone_from(&retitle.separated_title);
                }
                let sources = self.sources.get(&node.id).cloned().unwrap_or_default();
                let seam_blocks = self.seam_blocks.get(&node.id).cloned();
                let raw_ext_b = self.raw_ext_b.contains(&node.id);
                let illustrated = self.illustrated.contains(&node.id);
                // A split chapter always has a block, even if its joined text prints nothing.
                let blocks = if node.blocks.is_empty() {
                    vec![Block::paragraph(vec![Inline::Text(String::new())])]
                } else {
                    node.blocks.clone()
                };
                for seam in &host.seams {
                    let guest = seam.guest;
                    self.sources.insert(guest, sources.clone());
                    match &seam_blocks {
                        Some(seam_blocks) => self.seam_blocks.insert(guest, seam_blocks.clone()),
                        None => self.seam_blocks.remove(&guest),
                    };
                    set_membership(&mut self.raw_ext_b, guest, raw_ext_b);
                    set_membership(&mut self.illustrated, guest, illustrated);
                }
                siblings.push(node);
                siblings.extend(host.seams.iter().map(|seam| LiteraryNode {
                    id: seam.guest,
                    kind: seam.guest_kind,
                    title: seam.guest_title.clone(),
                    blocks: blocks.clone(),
                    children: Vec::new(),
                }));
            }
        }
        for node in siblings.iter_mut() {
            self.split_in(&mut node.children, hosts);
        }
    }

    /// Restores a merge in the projection: folds each guest, and the blocks at its seam, into
    /// its host.
    pub(crate) fn merge_seams(
        &mut self,
        nodes: &mut Vec<LiteraryNode>,
        delta: &SeamDelta,
        overrides: &BTreeMap<AssetId, ImageSpec>,
    ) {
        let hosts: HashMap<NodeId, &HostSeams> = delta.hosts.iter().map(|h| (h.host, h)).collect();
        self.merge_in(nodes, &hosts, overrides);
    }

    fn merge_in(
        &mut self,
        siblings: &mut Vec<LiteraryNode>,
        hosts: &HashMap<NodeId, &HostSeams>,
        overrides: &BTreeMap<AssetId, ImageSpec>,
    ) {
        if siblings.iter().any(|n| hosts.contains_key(&n.id)) {
            let mut old = std::mem::take(siblings).into_iter().peekable();
            while let Some(mut node) = old.next() {
                if let Some(host) = hosts.get(&node.id) {
                    let mut seam_blocks = self.seam_blocks.remove(&node.id).unwrap_or_default();
                    if let Some(retitle) = &host.retitle {
                        node.title.clone_from(&retitle.joined_title);
                        seam_blocks.push(retitle.joined_head.clone());
                    }
                    let mut sources = self.sources.remove(&node.id).unwrap_or_default();
                    // A restored split shares the joined projection with each guest, so
                    // folding it back must not count those sources or seam blocks twice.
                    let mut known: HashSet<*const LiteraryNode> = sources
                        .iter()
                        .map(|source| ptr::from_ref(*source))
                        .collect();
                    for seam in &host.seams {
                        seam_blocks.extend(seam.separator.iter().cloned());
                        if old.peek().is_some_and(|guest| guest.id == seam.guest) {
                            old.next();
                        }
                        for source in self.sources.remove(&seam.guest).unwrap_or_default() {
                            if known.insert(ptr::from_ref(source)) {
                                sources.push(source);
                            }
                        }
                        for block in self.seam_blocks.remove(&seam.guest).unwrap_or_default() {
                            if !seam_blocks.contains(&block) {
                                seam_blocks.push(block);
                            }
                        }
                        self.raw_ext_b.remove(&seam.guest);
                        self.illustrated.remove(&seam.guest);
                    }
                    self.sources.insert(node.id, sources);
                    self.seam_blocks.insert(node.id, seam_blocks);
                    node.blocks = self.blocks(node.id, overrides);
                }
                siblings.push(node);
            }
        }
        for node in siblings.iter_mut() {
            self.merge_in(&mut node.children, hosts, overrides);
        }
    }
}

fn set_membership(set: &mut HashSet<NodeId>, id: NodeId, member: bool) {
    if member {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

fn scan_node_blocks(
    node: &LiteraryNode,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    scan: &mut impl FnMut(&str),
) -> (bool, bool) {
    fn scan_inlines(inlines: &[Inline], scan: &mut impl FnMut(&str)) {
        for inl in inlines {
            match inl {
                Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => scan(t),
                Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
                    scan_inlines(ch, scan);
                }
                Inline::Ruby { base, annotation } => {
                    scan(base);
                    scan(annotation);
                }
                Inline::LineBreak => {}
            }
        }
    }

    fn scan_blocks(
        blocks: &[Block],
        node_id: NodeId,
        path: &mut Vec<usize>,
        overrides: &BTreeMap<AssetId, ImageSpec>,
        scan: &mut impl FnMut(&str),
        illustrated: &mut bool,
    ) -> bool {
        let mut uses_scene_break = false;
        let mut idx = 0;
        while idx < blocks.len() {
            match &blocks[idx] {
                Block::Paragraph { content, .. }
                | Block::Heading { content, .. }
                | Block::Preformatted { content, .. } => {
                    scan_inlines(content, scan);
                }
                Block::BlockQuote(inner) => {
                    path.push(idx);
                    uses_scene_break |=
                        scan_blocks(inner, node_id, path, overrides, scan, illustrated);
                    path.pop();
                }
                Block::List { items, .. } => {
                    for item in items {
                        scan_inlines(item, scan);
                    }
                }
                Block::Table { headers, rows } => {
                    for cell in headers {
                        scan_inlines(cell, scan);
                    }
                    for row in rows {
                        for cell in row {
                            scan_inlines(cell, scan);
                        }
                    }
                }
                Block::Image { asset_id, .. } => {
                    *illustrated = true;
                    let spec = overrides.get(asset_id).unwrap_or(ImageSpec::default_ref());
                    let (printed, consumed) = spec.printed_caption_at(node_id, path, blocks, idx);
                    match printed {
                        Some(Caption::Text(caption)) => scan(caption),
                        Some(Caption::Paired(inlines)) => scan_inlines(inlines, scan),
                        None => {}
                    }
                    idx += usize::from(consumed);
                }
                Block::SceneBreak => uses_scene_break = true,
            }
            idx += 1;
        }
        uses_scene_break
    }

    let mut illustrated = false;
    let scene = scan_blocks(
        &node.blocks,
        node.id,
        &mut Vec::new(),
        overrides,
        scan,
        &mut illustrated,
    );
    (scene, illustrated)
}

/// The family that ships with every runtime, named once as the default body family of a new
/// layout. Browser WASM loads no host fonts, so a character this family covers sets in it there.
fn bundled_default_family() -> &'static str {
    BUNDLED_DEFAULT_FONT
}

pub(crate) fn resolve_font_list_families(
    primaries: &[&str],
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> Vec<String> {
    let mut families: Vec<String> = Vec::new();
    for raw in primaries {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !families.iter().any(|f| f.eq_ignore_ascii_case(trimmed)) {
            families.push(trimmed.to_string());
        }
    }

    if let Some(reg) = fonts {
        let push_if_loaded = |families: &mut Vec<String>, cand: &str| -> bool {
            if reg.has_family(cand) && !families.iter().any(|f| f.eq_ignore_ascii_case(cand)) {
                families.push(cand.to_string());
                true
            } else {
                false
            }
        };
        // The bundled default follows the chosen families directly, so every character it covers
        // sets in it on every runtime and host. Fallbacks below, which may be host faces, only
        // reach characters that neither the chosen families nor the bundled default cover.
        push_if_loaded(&mut families, bundled_default_family());
        let lang = effective_lang.unwrap_or("");
        let variant = cjk_variant(lang);
        // Only append a same-script fallback when no family already in the stack (the requested
        // primaries and the bundled default) covers that script, and stop after the first loaded
        // fallback family that covers it so competing variants (e.g. Looped/Sans Thai) never
        // override an explicit Serif choice.
        if let Some(profile) = script_for_lang(lang)
            && !families
                .iter()
                .any(|f| reg.family_has_glyph(f, profile.sample))
        {
            for &cand in profile.fonts_for(variant) {
                if reg.family_has_glyph(cand, profile.sample) && push_if_loaded(&mut families, cand)
                {
                    break;
                }
            }
        }

        // CJK Extension B (SIP Plane 2, U+20000..=U+2FA1F) fallback:
        // Standard Noto Serif/Sans CJK faces cover BMP + only a handful of Jōyō Ext-B glyphs.
        // Append ONE loaded Ext-B family when either the document is CJK and the current stack
        // lacks broad Ext-B coverage, or the document contains actual Plane-2 characters missing
        // from the current stack (including non-CJK scholarly works quoting rare kanji/hanzi).
        let missing_ext_b: Vec<char> = ext_b_chars
            .iter()
            .copied()
            .filter(|&ch| !families.iter().any(|f| reg.family_has_glyph(f, ch)))
            .collect();
        let need_broad_ext_b =
            variant.is_some() && !families.iter().any(|f| reg.family_covers_cjk_ext_b(f));
        if !missing_ext_b.is_empty() || need_broad_ext_b {
            let mut added_ext_b = false;
            for &cand in HAN_PLANE_2_FONTS {
                let covers_need = if !missing_ext_b.is_empty() {
                    missing_ext_b
                        .iter()
                        .any(|&ch| reg.family_has_glyph(cand, ch))
                } else {
                    reg.family_covers_cjk_ext_b(cand)
                };
                if covers_need && push_if_loaded(&mut families, cand) {
                    added_ext_b = true;
                    break;
                }
            }
            if !added_ext_b {
                let dynamic = if !missing_ext_b.is_empty() {
                    reg.find_family_for_chars(&missing_ext_b, false, &families)
                } else {
                    reg.find_family_for_chars(&CJK_EXT_B_SAMPLES, true, &families)
                };
                if let Some(fam) = dynamic {
                    families.push(fam);
                }
            }
        }

        push_if_loaded(&mut families, "DejaVu Serif");
    }

    families
}

/// The layout as printed against `fonts`: an optional font (monospace, chapter heading, drop cap)
/// that the registry does not hold is dropped, so its text uses the body font and preflight reports
/// the one cause as one structured warning, without Typst adding "unknown font family" for it.
pub(crate) fn with_loaded_optional_fonts<'a>(
    layout: &'a LayoutSpec,
    fonts: Option<&FontRegistry>,
) -> Cow<'a, LayoutSpec> {
    let Some(fonts) = fonts else {
        return Cow::Borrowed(layout);
    };
    let unloaded = |family: &str| !fonts.has_family(family.trim());
    let monospace = layout.monospace_font().is_some_and(unloaded);
    let heading = layout
        .chapter_heading_font
        .as_deref()
        .is_some_and(|f| !f.trim().is_empty() && unloaded(f));
    let drop_cap = matches!(
        &layout.drop_cap,
        DropCapStyle::Typographic { font_family: Some(f), .. } if unloaded(f)
    );
    if !(monospace || heading || drop_cap) {
        return Cow::Borrowed(layout);
    }
    let mut printed = layout.clone();
    if monospace {
        printed.monospace_font = None;
    }
    if heading {
        printed.chapter_heading_font = None;
    }
    if drop_cap && let DropCapStyle::Typographic { font_family, .. } = &mut printed.drop_cap {
        *font_family = None;
    }
    Cow::Owned(printed)
}

/// Complete resolved font stack for one physical volume: shared single source of truth across
/// Typst markup emission, `.typ` bundle export, and crash-attribution font quarantine.
pub(crate) struct VolumeFontStack<'a> {
    /// Layout with any unloaded optional font (heading, monospace, drop cap) filtered out so
    /// markup emission and family resolution see the exact same effective font slots.
    pub(crate) printed_layout: Cow<'a, LayoutSpec>,
    pub(crate) ext_b_chars: Vec<char>,
    pub(crate) extra_script_fallbacks: Vec<String>,
    /// Case-insensitively deduplicated union of every family emitted for the body, heading,
    /// typographic drop cap, dynamic script fallbacks, and any dry-run `extra_primaries`.
    pub(crate) all_families: Vec<String>,
}

/// Resolves the exact font families a volume emits into Typst markup, plus any optional dry-run
/// candidate `extra_primaries`. Resolves the body font stack alone first so a script-specific
/// heading or drop-cap font never hides a body script fallback.
pub(crate) fn resolve_volume_font_stack<'a>(
    text: &FontScanText<'_>,
    book: &'a PhysicalBook,
    nodes: &[&LiteraryNode],
    fonts: Option<&FontRegistry>,
    extra_primaries: &[&str],
) -> VolumeFontStack<'a> {
    let eff_lang = text.work.language_for(&book.layout);
    let printed_layout = with_loaded_optional_fonts(&book.layout, fonts);
    let body = printed_layout.font_family.trim();
    let mut ext_b_chars = collect_cjk_ext_b_chars(nodes);
    for &extra in text.extra_text {
        collect_cjk_ext_b_from_str(extra, &mut ext_b_chars);
    }
    let body_base_families = resolve_font_list_families(&[body], eff_lang, fonts, &ext_b_chars);
    let extra_script_fallbacks = fonts
        .map(|reg| collect_volume_fallback_families(text, book, nodes, reg, &body_base_families))
        .unwrap_or_default();

    let mut seen: HashSet<String> = HashSet::new();
    let mut all_families: Vec<String> = Vec::new();
    let mut record = |fam: String| {
        if seen.insert(fam.to_lowercase()) {
            all_families.push(fam);
        }
    };
    for fam in body_base_families {
        record(fam);
    }
    for fam in &extra_script_fallbacks {
        record(fam.clone());
    }
    if let Some(ref hf) = printed_layout.chapter_heading_font
        && !hf.trim().is_empty()
    {
        for fam in resolve_font_list_families(&[hf.trim(), body], eff_lang, fonts, &ext_b_chars) {
            record(fam);
        }
    }
    if let Some(cf) = printed_layout.monospace_font() {
        for fam in resolve_font_list_families(&[cf, body], eff_lang, fonts, &ext_b_chars) {
            record(fam);
        }
    }
    if let crate::model::DropCapStyle::Typographic {
        font_family: Some(ref dc),
        ..
    } = printed_layout.drop_cap
        && !dc.trim().is_empty()
    {
        for fam in resolve_font_list_families(&[dc.trim(), body], eff_lang, fonts, &ext_b_chars) {
            record(fam);
        }
    }
    for &extra in extra_primaries {
        let trimmed = extra.trim();
        if !trimmed.is_empty() {
            for fam in resolve_font_list_families(&[trimmed, body], eff_lang, fonts, &ext_b_chars) {
                record(fam);
            }
        }
    }

    VolumeFontStack {
        printed_layout,
        ext_b_chars,
        extra_script_fallbacks,
        all_families,
    }
}

/// Returns `true` when `s` contains any CJK ideograph, Kana, Hangul, CJK punctuation, or
/// fullwidth character across the BMP, Kana Extended, CJK Extensions B through H, and Hangul
/// Jamo Extended-A/B blocks.
pub fn str_contains_cjk(s: &str) -> bool {
    if s.is_ascii() {
        return false;
    }
    // Every range below starts at or above U+1100, whose UTF-8 form opens with 0xE1. A whole
    // manuscript is checked after each settings change, so accented letters are never decoded.
    let mut candidates = s
        .bytes()
        .enumerate()
        .filter(|&(_, byte)| byte >= 0xE1)
        .filter_map(|(at, _)| s[at..].chars().next());
    candidates.any(|ch| {
        matches!(
            ch as u32,
            0x1100..=0x11FF
                | 0x2E80..=0x9FFF
                | 0xA960..=0xA97F
                | 0xAC00..=0xD7AF
                | 0xD7B0..=0xD7FF
                | 0xF900..=0xFAFF
                | 0xFE30..=0xFE4F
                | 0xFF00..=0xFFEF
                | 0x1B000..=0x1B2FF
                | 0x20000..=0x2FA1F
                | 0x30000..=0x323AF
        )
    })
}

/// Returns `true` when a BCP-47 language tag selects a Chinese, Japanese, or Korean script.
pub fn is_cjk_language(lang: &str) -> bool {
    script_for_lang(lang)
        .is_some_and(|p| matches!(p.script, Script::Han | Script::Kana | Script::Hangul))
}

/// Returns `true` when a font family name is a known CJK typeface or contains CJK characters.
pub fn font_family_hints_cjk(family: &str) -> bool {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return false;
    }
    if str_contains_cjk(trimmed) {
        return true;
    }
    if SCRIPTS
        .iter()
        .filter(|p| {
            matches!(
                p.script,
                Script::Han | Script::Kana | Script::Hangul | Script::HanPlane2
            )
        })
        .any(|p| {
            p.fonts.iter().any(|f| f.eq_ignore_ascii_case(trimmed))
                || p.cjk_fonts
                    .iter()
                    .any(|(_, fams)| fams.iter().any(|f| f.eq_ignore_ascii_case(trimmed)))
        })
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    [
        "cjk",
        "mincho",
        "meiryo",
        "hiragino",
        "simsun",
        "simhei",
        "mingliu",
        "songti",
        "heiti",
        "kaiti",
        "fangsong",
        "batang",
        "gulim",
        "dotum",
        "malgun",
        "source han",
        "hanamin",
        "hanazono",
        "plangothic",
        "babelstone han",
        "ipamj",
        "ipagothic",
        "ipapgothic",
        "jigmo",
        "yu gothic",
        "ms gothic",
        "ms pgothic",
        "apple sd gothic",
        "nanumgothic",
        "nanum gothic",
        "nanummyeongjo",
        "nanum myeongjo",
        "noto serif sc",
        "noto serif tc",
        "noto serif hk",
        "noto serif jp",
        "noto serif kr",
        "noto sans sc",
        "noto sans tc",
        "noto sans hk",
        "noto sans jp",
        "noto sans kr",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn added_page_contains_cjk(page: &AddedPage) -> bool {
    str_contains_cjk(&page.name)
        || page.heading.as_deref().is_some_and(str_contains_cjk)
        || page.text.as_deref().is_some_and(str_contains_cjk)
        || page.source.as_deref().is_some_and(str_contains_cjk)
}

fn inlines_contain_cjk(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => str_contains_cjk(s),
        Inline::Ruby { base, annotation } => str_contains_cjk(base) || str_contains_cjk(annotation),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            inlines_contain_cjk(children)
        }
        Inline::LineBreak => false,
    })
}

fn block_contains_cjk(block: &Block) -> bool {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => inlines_contain_cjk(content),
        Block::SceneBreak => false,
        Block::BlockQuote(blocks) => blocks.iter().any(block_contains_cjk),
        Block::List { items, .. } => items.iter().any(|item| inlines_contain_cjk(item)),
        Block::Table { headers, rows } => {
            headers.iter().any(|h| inlines_contain_cjk(h))
                || rows
                    .iter()
                    .any(|row| row.iter().any(|cell| inlines_contain_cjk(cell)))
        }
        Block::Image { alt, caption, .. } => {
            str_contains_cjk(alt) || caption.as_deref().is_some_and(str_contains_cjk)
        }
    }
}

fn node_contains_cjk(node: &LiteraryNode) -> bool {
    str_contains_cjk(&node.title)
        || node.blocks.iter().any(block_contains_cjk)
        || node.children.iter().any(node_contains_cjk)
}

/// Returns `true` when any rendered text, language tag, chrome field, image caption override, or
/// configured font family in `project` requires CJK font coverage.
pub fn project_needs_cjk_fonts(project: &Project) -> bool {
    let ProjectSource::Literary(work) = &project.source else {
        return false;
    };

    if work.effective_language().is_some_and(is_cjk_language)
        || work
            .metadata
            .language
            .as_deref()
            .is_some_and(is_cjk_language)
    {
        return true;
    }

    if str_contains_cjk(&work.metadata.title)
        || work.metadata.authors.iter().any(|a| str_contains_cjk(a))
    {
        return true;
    }

    for vol in &project.volumes {
        if str_contains_cjk(&vol.title)
            || vol.subtitle.as_deref().is_some_and(str_contains_cjk)
            || vol.author_line.as_deref().is_some_and(str_contains_cjk)
            || vol.layout.language().is_some_and(is_cjk_language)
            || str_contains_cjk(vol.toc.effective_title(work.language_for(&vol.layout)))
            || font_family_hints_cjk(&vol.layout.font_family)
            || vol
                .layout
                .chapter_heading_font
                .as_deref()
                .is_some_and(font_family_hints_cjk)
            || vol
                .layout
                .monospace_font
                .as_deref()
                .is_some_and(font_family_hints_cjk)
            || matches!(
                &vol.layout.drop_cap,
                DropCapStyle::Typographic {
                    font_family: Some(fam),
                    ..
                } if font_family_hints_cjk(fam)
            )
            || vol
                .layout
                .chapter_label_text
                .as_deref()
                .is_some_and(str_contains_cjk)
            || str_contains_cjk(&vol.layout.scene_break_glyph)
            || vol
                .layout
                .end_page_title
                .as_deref()
                .is_some_and(str_contains_cjk)
            || vol
                .layout
                .end_page_subtitle
                .as_deref()
                .is_some_and(str_contains_cjk)
            || vol.layout.added_pages.iter().any(added_page_contains_cjk)
        {
            return true;
        }
    }

    for spec in project.image_overrides.values() {
        if spec
            .caption_override
            .as_deref()
            .is_some_and(str_contains_cjk)
            || spec
                .occurrence_caption_overrides
                .values()
                .any(|cap| str_contains_cjk(cap))
        {
            return true;
        }
    }

    work.tree.iter().any(node_contains_cjk)
}

/// Returns `true` when any text or font field in a [`TypographyPatch`] requires CJK font coverage.
pub fn typography_patch_needs_cjk_fonts(patch: &TypographyPatch) -> bool {
    patch
        .font_family
        .as_deref()
        .is_some_and(font_family_hints_cjk)
        || patch
            .language
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(is_cjk_language)
        || patch
            .chapter_heading_font
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(font_family_hints_cjk)
        || patch
            .monospace_font
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(font_family_hints_cjk)
        || matches!(
            &patch.drop_cap,
            Some(DropCapStyle::Typographic {
                font_family: Some(fam),
                ..
            }) if font_family_hints_cjk(fam)
        )
        || patch.title.as_deref().is_some_and(str_contains_cjk)
        || patch
            .subtitle
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .author_line
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .toc
            .as_ref()
            .and_then(|t| t.title.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .chapter_label_text
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .scene_break_glyph
            .as_deref()
            .is_some_and(str_contains_cjk)
        || patch
            .end_page_title
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .end_page_subtitle
            .as_ref()
            .and_then(|o| o.as_deref())
            .is_some_and(str_contains_cjk)
        || patch
            .added_pages
            .as_deref()
            .is_some_and(|pages| pages.iter().any(added_page_contains_cjk))
}

/// Parses a raw `.quire-preset.json` payload (within [`MAX_PRESET_JSON_BYTES`]) and returns
/// `(referenced_font_families, hints_cjk)` so native adapters can attach lazy CJK system fonts
/// before `apply_preset` checks font availability.
pub fn preset_json_cjk_requirements(preset_json: &str) -> (Vec<String>, bool) {
    if preset_json.len() > MAX_PRESET_JSON_BYTES {
        return (Vec::new(), false);
    }
    let trimmed = preset_json.strip_prefix('\u{feff}').unwrap_or(preset_json);
    let Ok(preset) = serde_json::from_str::<CraftPreset>(trimmed) else {
        return (Vec::new(), false);
    };
    let mut families = Vec::new();
    let mut push_family = |raw: &str| {
        let name = raw.trim();
        if !name.is_empty()
            && !families
                .iter()
                .any(|f: &String| f.eq_ignore_ascii_case(name))
        {
            families.push(name.to_string());
        }
    };
    push_family(&preset.layout.font_family);
    if let Some(ref hf) = preset.layout.chapter_heading_font {
        push_family(hf);
    }
    if let Some(ref mono) = preset.layout.monospace_font {
        push_family(mono);
    }
    if let PresetDropCapSpec::Typographic {
        font_family: Some(ref dc),
        ..
    } = preset.layout.drop_cap
    {
        push_family(dc);
    }
    let needs_cjk = families.iter().any(|f| font_family_hints_cjk(f))
        || str_contains_cjk(&preset.toc.title)
        || preset
            .layout
            .chapter_label_text
            .as_deref()
            .is_some_and(str_contains_cjk)
        || str_contains_cjk(&preset.layout.scene_break_glyph);
    (families, needs_cjk)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::path::Path;
    use std::time::Instant;

    use super::{
        CjkVariant, LOWEST_PROFILED_CP, SCRIPTS, Script, cjk_variant,
        collect_volume_fallback_families, fallback_script_bucket, is_cursive_joining_char,
        is_rtl_script_char, script_for_char, script_for_lang,
    };
    use crate::diagnostics::WarningDetail;
    use crate::model::{
        Block, DropCapStyle, Inline, LiteraryNode, NodeId, NodeKind, PhysicalBook, Project,
        TextDirection, Work, WorkMetadata,
    };
    use crate::typeset::fonts::FontRegistry;
    use crate::typeset::markup::{
        generate_typst_source, generate_typst_source_with_options, volume_zero_heading_tracking,
    };
    use crate::typeset::preflight::collect_content_warnings;

    fn load_bundled_font(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts")
            .join(name);
        std::fs::read(&path).expect("read bundled test font")
    }

    #[test]
    fn script_table_ranges_are_disjoint_and_samples_lie_in_their_own_profile() {
        let mut ranges: Vec<(u32, u32, Script)> = SCRIPTS
            .iter()
            .flat_map(|p| p.ranges.iter().map(move |&(lo, hi)| (lo, hi, p.script)))
            .collect();
        ranges.sort_by_key(|&(lo, _, _)| lo);
        for &(lo, hi, script) in &ranges {
            assert!(lo <= hi, "{script:?} range {lo:#X}..={hi:#X} is inverted");
            assert!(lo >= LOWEST_PROFILED_CP);
        }
        for pair in ranges.windows(2) {
            assert!(
                pair[0].1 < pair[1].0,
                "{:?} and {:?} ranges overlap at {:#X}",
                pair[0].2,
                pair[1].2,
                pair[1].0
            );
        }
        for profile in SCRIPTS {
            assert_eq!(
                script_for_char(profile.sample).map(|p| p.script),
                Some(profile.script),
                "sample of {:?} must resolve to its own profile",
                profile.script
            );
            assert!(
                profile.lang_tags.is_empty() || !profile.fonts.is_empty(),
                "{:?} selects by language but lists no fallback fonts",
                profile.script
            );
        }
    }

    #[test]
    fn language_tag_and_codepoint_resolve_to_the_same_script_profile() {
        let cases = [
            ("ar", 'ب', Script::Arabic),
            ("fa-IR", 'پ', Script::Arabic),
            ("he", 'ש', Script::Hebrew),
            ("hi", 'क', Script::Devanagari),
            ("mr", 'म', Script::Devanagari),
            ("bn", 'ক', Script::Bengali),
            ("th", 'ก', Script::Thai),
            ("ko", '한', Script::Hangul),
            ("ja", 'あ', Script::Kana),
            ("ja", 'カ', Script::Kana),
            ("zh", '中', Script::Han),
            ("zh-Hant", '國', Script::Han),
        ];
        for (lang, ch, script) in cases {
            assert_eq!(
                script_for_lang(lang).map(|p| p.script),
                Some(script),
                "language {lang}"
            );
            assert_eq!(
                script_for_char(ch).map(|p| p.script),
                Some(script),
                "code point U+{:04X}",
                ch as u32
            );
        }
        for lang in ["", "en", "fr-CA", "mn"] {
            assert!(script_for_lang(lang).is_none(), "language {lang:?}");
        }
        for ch in ['A', 'é', 'Ω', 'Ж'] {
            assert!(script_for_char(ch).is_none(), "U+{:04X}", ch as u32);
        }
    }

    #[test]
    fn history_samples_plane_two_at_the_same_boundary_as_the_manuscript() {
        let chars: Vec<char> = ('\u{20000}'..='\u{20020}').collect();
        let limit = super::CJK_EXT_B_SAMPLE_COUNT;
        let node = |id, block| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: String::new(),
            blocks: vec![block],
            children: vec![],
        };
        let text = Inline::Text(chars[limit - 1..].iter().collect());
        for block in [
            Block::paragraph(vec![text.clone()]),
            Block::BlockQuote(vec![Block::paragraph(vec![Inline::Strong(vec![
                text.clone(),
            ])])]),
            Block::List {
                ordered: false,
                items: vec![vec![text]],
                start: None,
                list_style: None,
            },
            Block::paragraph(vec![Inline::Ruby {
                base: chars[limit - 1].to_string(),
                annotation: chars[limit..].iter().collect(),
            }]),
        ] {
            for count in [limit - 1, limit, limit + 1] {
                let prefix = chars[..count].iter().collect();
                let nodes = [
                    node(1, Block::paragraph(vec![Inline::Text(prefix)])),
                    node(2, block.clone()),
                ];
                let mut summary = super::FontScanSummary::default();
                let outline = summary.outline(&nodes, &BTreeMap::new());
                let samples = super::collect_cjk_ext_b_chars(&[&nodes[0], &nodes[1]]);
                assert_eq!(samples[..limit], chars[..limit]);
                assert_eq!(
                    super::ext_b_samples(&[&outline[0], &outline[1]], Some(&summary)),
                    samples
                );
            }
        }
    }

    /// History can restore a split and its merge any number of times: each side of a restored
    /// split covers every glyph of the joined chapter, and folding the sides back together
    /// counts each source once.
    #[test]
    fn restored_splits_cover_both_sides_and_merges_count_each_source_once() {
        use crate::structure::seams::{HostSeams, Seam, SeamDelta};
        let chapter = |id, title: &str, text: &str| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(text.into())])],
            children: vec![],
        };
        let nodes = [chapter(1, "One", "Alpha"), chapter(2, "Two", "\u{3a9}mega")];
        let delta = SeamDelta {
            hosts: vec![HostSeams {
                host: NodeId(1),
                retitle: None,
                seams: vec![Seam {
                    at: 1,
                    separator: vec![Block::heading(2, vec![Inline::Text("Zeta".into())])],
                    guest: NodeId(2),
                    guest_kind: NodeKind::Chapter,
                    guest_title: "Two".into(),
                    prefix: vec![],
                }],
            }],
        };
        let overrides = BTreeMap::new();
        let mut summary = super::FontScanSummary::default();
        let mut tree = summary.outline(&nodes, &overrides);
        let cycles = 20;
        for _ in 0..cycles {
            summary.merge_seams(&mut tree, &delta, &overrides);
            assert_eq!(tree.len(), 1);
            summary.split_seams(&mut tree, &delta);
            assert_eq!(tree.len(), 2);
            for node in &tree {
                let text: String = node.blocks.iter().map(Block::plain_text).collect();
                for glyph in ['A', '\u{3a9}', 'Z'] {
                    assert!(text.contains(glyph), "node {}: {text:?}", node.id.0);
                }
            }
        }
        for id in [NodeId(1), NodeId(2)] {
            assert_eq!(summary.sources_of(id).len(), 2);
            // A separator is added once per restored merge, never once per earlier copy.
            assert!(summary.seam_blocks[&id].len() <= cycles);
        }
    }

    #[test]
    fn cjk_variant_selects_regional_han_fonts_first() {
        let han = script_for_char('中').expect("Han profile");
        let cases = [
            ("zh", CjkVariant::Sc, "Noto Serif CJK SC"),
            ("zh-CN", CjkVariant::Sc, "Noto Serif CJK SC"),
            ("zh-Hant", CjkVariant::Tc, "Noto Serif CJK TC"),
            ("zh-TW", CjkVariant::Tc, "Noto Serif CJK TC"),
            ("zh-HK", CjkVariant::Hk, "Noto Serif CJK HK"),
            ("zh_hk", CjkVariant::Hk, "Noto Serif CJK HK"),
            ("ja-JP", CjkVariant::Jp, "Noto Serif CJK JP"),
            ("ko", CjkVariant::Kr, "Noto Serif CJK KR"),
        ];
        for (lang, variant, first) in cases {
            assert_eq!(cjk_variant(lang), Some(variant), "language {lang}");
            assert_eq!(han.fonts_for(Some(variant)).first(), Some(&first));
        }
        for lang in ["en", "ar", "th", ""] {
            assert_eq!(cjk_variant(lang), None, "language {lang:?}");
        }
        assert_eq!(han.fonts_for(None).first(), Some(&"Noto Serif CJK SC"));
        let kana = script_for_char('あ').expect("Kana profile");
        assert_eq!(kana.fonts_for(Some(CjkVariant::Sc)), kana.fonts);
    }

    #[test]
    fn connected_scripts_are_joining_or_headline_scripts_only() {
        let connected = [
            ('ب', "Arabic"),
            ('\u{FEFB}', "Arabic presentation form"),
            ('\u{10EC2}', "Arabic Extended-C"),
            ('ܐ', "Syriac"),
            ('ߊ', "NKo"),
            ('ࡀ', "Mandaic"),
            ('\u{10D00}', "Hanifi Rohingya"),
            ('\u{1E900}', "Adlam"),
            ('ᠠ', "Mongolian"),
            ('\u{11660}', "Mongolian Supplement"),
            ('क', "Devanagari"),
            ('\u{A8F2}', "Devanagari Extended"),
            ('\u{11B00}', "Devanagari Extended-A"),
            ('ক', "Bengali"),
            ('ਕ', "Gurmukhi"),
            ('\u{A807}', "Sylheti Nagri"),
            ('\u{1158E}', "Siddham"),
            ('\u{1160E}', "Modi"),
            ('\u{11191}', "Sharada"),
            ('\u{119AE}', "Nandinagari"),
        ];
        for (ch, name) in connected {
            assert!(is_cursive_joining_char(ch), "{name} U+{:04X}", ch as u32);
        }
        let detached = [
            ('A', "Latin"),
            ('é', "Latin-1"),
            ('Ω', "Greek"),
            ('Ж', "Cyrillic"),
            ('ש', "Hebrew"),
            ('中', "CJK"),
            ('한', "Hangul"),
            ('あ', "Hiragana"),
            ('ก', "Thai"),
            ('ཀ', "Tibetan"),
            ('\u{E000}', "Private Use"),
        ];
        for (ch, name) in detached {
            assert!(!is_cursive_joining_char(ch), "{name} U+{:04X}", ch as u32);
        }
        // Fine-grained fallback miss-cap buckets keep rare sub-blocks separate from core blocks.
        assert_ne!(
            fallback_script_bucket('中', None).0,
            fallback_script_bucket('\u{3400}', None).0
        );
        assert_ne!(
            fallback_script_bucket('あ', None).0,
            fallback_script_bucket('ア', None).0
        );
        assert_ne!(
            fallback_script_bucket('\u{E000}', None).0,
            fallback_script_bucket('\u{F0000}', None).0
        );
    }

    #[test]
    fn rtl_scripts_match_direction_independently_of_connection() {
        for ch in [
            'ש',
            'ب',
            'ܐ',
            'ހ',
            'ߊ',
            'ࠀ',
            'ࡀ',
            '\u{FB1D}',
            '\u{10900}',
            '\u{1E900}',
        ] {
            assert!(is_rtl_script_char(ch), "U+{:04X}", ch as u32);
        }
        for ch in ['A', 'क', 'ᠠ', 'ཀ', '中', 'ก'] {
            assert!(!is_rtl_script_char(ch), "U+{:04X}", ch as u32);
        }
    }

    #[test]
    fn devanagari_and_mongolian_chapters_skip_drop_caps_and_zero_heading_tracking() {
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_font("LiberationSerif-Regular.ttf"));
        let opening = |title: &str, body: &str| {
            let work = Work {
                metadata: WorkMetadata {
                    title: "Scripts".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: title.into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(body.into())])],
                    children: Vec::new(),
                }],
                ..Default::default()
            };
            let mut book = Project::from_work(work.clone()).volumes[0].clone();
            book.layout.drop_cap = DropCapStyle::Typographic {
                font_family: None,
                lines: 3,
                gap_mm: 2.0,
            };
            (work, book)
        };
        let render = |work: &Work, book: &PhysicalBook| {
            let nodes = work.reading_order_nodes();
            let warnings = collect_content_warnings(
                work,
                book,
                &nodes,
                false,
                &fonts,
                &BTreeMap::new(),
                &HashMap::new(),
                &HashMap::new(),
                &BTreeSet::new(),
                &work.whole_work_chapter_numbers(),
            );
            let skipped = warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::DropCapCursiveSkipped)));
            let markup =
                generate_typst_source(work, book, &nodes, &HashMap::new(), &BTreeMap::new());
            (skipped, markup)
        };

        let (latin_work, latin_book) = opening(
            "Opening",
            "Once upon a time there lived a binder who sewed books by hand.",
        );
        let (latin_skipped, latin_markup) = render(&latin_work, &latin_book);
        assert!(!latin_skipped);
        assert!(latin_markup.contains("#quire-dropcap("));
        assert!(!volume_zero_heading_tracking(&latin_work, &latin_book));

        let connected = [
            (
                "Devanagari",
                "पहला अध्याय",
                "एक समय की बात है जब एक जिल्दसाज़ हाथ से किताबें सिलता था।",
            ),
            (
                "Mongolian",
                "ᠨᠢᠭᠡᠳᠦᠭᠡᠷ ᠪᠦᠯᠦᠭ",
                "ᠡᠷᠲᠡ ᠤᠷᠢᠳᠠ ᠨᠢᠭᠡ ᠨᠣᠮ ᠤᠶᠠᠭᠴᠢ ᠭᠠᠷ ᠢᠶᠠᠷ ᠨᠣᠮ ᠤᠶᠠᠳᠠᠭ ᠪᠠᠢᠵᠠᠢ᠃",
            ),
        ];
        for (name, title, body) in connected {
            let (work, book) = opening(title, body);
            let (skipped, markup) = render(&work, &book);
            assert!(skipped, "{name} chapter must report the skipped drop cap");
            assert!(
                !markup.contains("#quire-dropcap("),
                "{name} chapter must not emit a drop cap"
            );
            assert!(
                volume_zero_heading_tracking(&work, &book),
                "{name} heading must zero tracking"
            );
            assert!(
                markup.contains("tracking: 0pt"),
                "{name} heading rules must emit zero tracking"
            );
        }
    }

    #[test]
    fn family_index_and_fallback_scan_stay_fast_and_bounded_with_many_uncovered_chars() {
        let mut single = FontRegistry::new();
        single.add_font_bytes(load_bundled_font("LiberationSerif-Regular.ttf"));
        single.add_font_bytes(load_bundled_font("LiberationSerif-Bold.ttf"));
        single.add_font_bytes(load_bundled_font("LiberationSerif-Italic.ttf"));
        assert!(single.has_family("Liberation Serif"));
        assert!(single.has_family("liberation serif"));
        assert!(!single.has_family("Missing Family"));
        assert!(single.family_has_bold("LIBERATION SERIF"));
        assert!(single.family_has_italic("liberation serif"));
        assert!(single.family_has_glyph("Liberation Serif", 'A'));
        assert!(!single.family_has_glyph("Liberation Serif", '\u{E000}'));

        // Replicate into >1,000 faces to simulate a large OS font registry.
        let mut large = FontRegistry::new();
        for _ in 0..350 {
            large.extend_from(&single);
        }
        assert!(large.face_count() >= 1000);
        assert!(large.has_family("Liberation Serif"));
        assert!(large.family_has_glyph("Liberation Serif", 'Z'));

        // 2,000 distinct uncovered PUA code points + 2,000 distinct uncovered CJK Ext-B code points
        // followed by normal Latin text that Liberation Serif DOES cover.
        let mut huge_text = String::with_capacity(16_000);
        for cp in 0xE000u32..0xE7D0u32 {
            if let Some(ch) = char::from_u32(cp) {
                huge_text.push(ch);
            }
        }
        for cp in 0x20000u32..0x207D0u32 {
            if let Some(ch) = char::from_u32(cp) {
                huge_text.push(ch);
            }
        }
        huge_text.push_str(" Final Latin sentence.");

        let work = Work {
            metadata: WorkMetadata {
                title: String::new(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(huge_text)])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut proj = Project::from_work(work);
        proj.volumes[0].title.clear();
        proj.volumes[0].toc.enabled = false;
        proj.volumes[0].layout.include_end_page = false;
        proj.volumes[0].layout.scene_break_glyph.clear();
        let work_ref = proj.work().unwrap();
        let nodes = work_ref.reading_order_nodes();

        let started = Instant::now();
        let extras = collect_volume_fallback_families(
            &super::FontScanText::new(
                work_ref,
                &work_ref.resolved_titles(),
                &proj.image_overrides,
                true,
                super::SceneArtwork::Project(&proj.custom_assets),
                &work_ref.whole_work_chapter_numbers(),
            ),
            &proj.volumes[0],
            &nodes,
            &large,
            &["NonExistentBaseFont".to_string()],
        );
        let elapsed = started.elapsed();

        assert!(
            extras
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "uncovered PUA/Ext-B runs must not starve later covered scripts: {extras:?}"
        );
        assert!(
            elapsed.as_secs_f64() < 0.5,
            "fallback scan with 4,000+ uncovered chars and 1,000+ faces took too long: {elapsed:?}"
        );

        // Also verify the global MAX_FALLBACK_SCAN_UNCOVERED_CHARS cap when uncovered code points
        // span hundreds of distinct Unicode blocks.
        let mut multi_block_text = String::with_capacity(4096);
        for block in 0x10000u32..0x1F000u32 {
            if block % 64 == 0
                && let Some(ch) = char::from_u32(block)
            {
                multi_block_text.push(ch);
            }
        }
        let multi_work = Work {
            metadata: WorkMetadata {
                title: String::new(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(multi_block_text)])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut multi_proj = Project::from_work(multi_work);
        multi_proj.volumes[0].title.clear();
        multi_proj.volumes[0].toc.enabled = false;
        multi_proj.volumes[0].layout.include_end_page = false;
        multi_proj.volumes[0].layout.scene_break_glyph.clear();
        let multi_work_ref = multi_proj.work().unwrap();
        let multi_nodes = multi_work_ref.reading_order_nodes();

        let started_multi = Instant::now();
        let multi_extras = collect_volume_fallback_families(
            &super::FontScanText::new(
                multi_work_ref,
                &multi_work_ref.resolved_titles(),
                &multi_proj.image_overrides,
                true,
                super::SceneArtwork::Project(&multi_proj.custom_assets),
                &multi_work_ref.whole_work_chapter_numbers(),
            ),
            &multi_proj.volumes[0],
            &multi_nodes,
            &large,
            &["Liberation Serif".to_string()],
        );
        let elapsed_multi = started_multi.elapsed();
        assert!(multi_extras.is_empty());
        assert!(
            elapsed_multi.as_secs_f64() < 0.5,
            "multi-block uncovered scan exceeded budget: {elapsed_multi:?}"
        );
    }

    /// Points the table directory entries named in `tables` at new bodies appended to `src`.
    fn with_replaced_tables(src: &[u8], tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
        let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
        let mut out = src.to_vec();
        for (tag, body) in tables {
            let rec = (0..num_tables)
                .map(|i| 12 + i * 16)
                .find(|&rec| &src[rec..rec + 4] == tag)
                .expect("bundled face has the table");
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
            let offset = out.len() as u32;
            out.extend_from_slice(body);
            out[rec + 8..rec + 12].copy_from_slice(&offset.to_be_bytes());
            out[rec + 12..rec + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
        }
        out
    }

    /// A Windows Unicode `name` table that names the face `family`, style Regular.
    fn name_table(family: &str) -> Vec<u8> {
        let names = [
            (1u16, family.to_string()),
            (2, "Regular".to_string()),
            (4, family.to_string()),
            (6, family.replace(' ', "")),
        ];
        let mut storage: Vec<u8> = Vec::new();
        let mut records: Vec<u8> = Vec::new();
        for (name_id, text) in &names {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for field in [
                3u16,
                1,
                0x0409,
                *name_id,
                utf16.len() as u16,
                storage.len() as u16,
            ] {
                records.extend_from_slice(&field.to_be_bytes());
            }
            storage.extend_from_slice(&utf16);
        }
        let mut table = Vec::new();
        table.extend_from_slice(&0u16.to_be_bytes());
        table.extend_from_slice(&(names.len() as u16).to_be_bytes());
        table.extend_from_slice(&((6 + records.len()) as u16).to_be_bytes());
        table.extend_from_slice(&records);
        table.extend_from_slice(&storage);
        table
    }

    /// A format 12 `cmap` table mapping exactly the inclusive `ranges` (sorted, disjoint) to
    /// existing glyphs of the bundled face.
    fn cmap_table(ranges: &[(u32, u32)]) -> Vec<u8> {
        let mut table = Vec::new();
        for field in [0u16, 1, 3, 10] {
            table.extend_from_slice(&field.to_be_bytes());
        }
        table.extend_from_slice(&12u32.to_be_bytes());
        table.extend_from_slice(&12u16.to_be_bytes());
        table.extend_from_slice(&0u16.to_be_bytes());
        table.extend_from_slice(&((16 + 12 * ranges.len()) as u32).to_be_bytes());
        table.extend_from_slice(&0u32.to_be_bytes());
        table.extend_from_slice(&(ranges.len() as u32).to_be_bytes());
        for &(lo, hi) in ranges {
            for field in [lo, hi, 3] {
                table.extend_from_slice(&field.to_be_bytes());
            }
        }
        table
    }

    /// The bundled regular face renamed to `family`. `coverage` of `Some(ranges)` replaces its
    /// character map with exactly those ranges; `None` keeps the bundled coverage.
    fn derived_face(family: &str, coverage: Option<&[(u32, u32)]>) -> Vec<u8> {
        let mut tables = vec![(*b"name", name_table(family))];
        if let Some(ranges) = coverage {
            tables.push((*b"cmap", cmap_table(ranges)));
        }
        with_replaced_tables(&load_bundled_font("LiberationSerif-Regular.ttf"), &tables)
    }

    /// Splits a Typst font expression (`"A"` or `("A", "B")`) into its family names.
    fn families_in_font_expr(expr: &str) -> Vec<String> {
        expr.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn fallback_for_a_character_the_bundled_default_covers_is_the_bundled_default_on_every_host() {
        let bundled_family = crate::model::LayoutSpec::default().font_family;
        let space = (0x20, 0x20);
        let project_faces = [
            derived_face("Symbol Body", Some(&[space, (0xE000, 0xE0FF)])),
            derived_face("Latin Body", Some(&[(0x20, 0x7E), (0xA0, 0xFF)])),
            derived_face("Greek Body", Some(&[space, (0x370, 0x3FF)])),
            derived_face("Full Body", None),
        ];
        let hebrew_host = (
            "NotoSerifHebrew-Regular.ttf",
            derived_face("Noto Serif Hebrew", Some(&[space, (0x5D0, 0x5EA)])),
        );
        let host_sets = [
            vec![
                ("DejaVuSerif.ttf", derived_face("DejaVu Serif", None)),
                hebrew_host.clone(),
            ],
            vec![
                ("HostGrotesk.ttf", derived_face("Host Grotesk", None)),
                hebrew_host,
            ],
        ];
        let registry = |hosts: &[(&str, Vec<u8>)], hosts_first: bool| {
            let mut reg = FontRegistry::new();
            let add_hosts = |reg: &mut FontRegistry| {
                for (name, bytes) in hosts {
                    assert!(reg.add_system_font_bytes(*name, bytes.clone()) > 0);
                }
            };
            if hosts_first {
                add_hosts(&mut reg);
            }
            for face in &project_faces {
                assert!(reg.add_font_bytes(face.clone()) > 0);
            }
            assert!(reg.add_font_bytes(load_bundled_font("LiberationSerif-Regular.ttf")) > 0);
            if !hosts_first {
                add_hosts(&mut reg);
            }
            reg
        };
        let mut registries = vec![("no host faces".to_string(), registry(&[], false))];
        for (set, hosts) in host_sets.iter().enumerate() {
            for hosts_first in [true, false] {
                registries.push((
                    format!("host set {set}, registered first: {hosts_first}"),
                    registry(hosts, hosts_first),
                ));
            }
        }

        let samples = ['A', 'é', 'α', 'Ω', 'Ж', 'ш', 'ש'];
        let bundled_only = &registries[0].1;
        for ch in samples {
            assert!(bundled_only.family_has_glyph(&bundled_family, ch));
        }
        let families = [
            "Symbol Body",
            "Latin Body",
            "Greek Body",
            "Full Body",
            bundled_family.as_str(),
        ];
        let text: String = samples.iter().flat_map(|&c| [c, ' ']).collect();

        let mut mismatches: Vec<String> = Vec::new();
        for lang in [None, Some("en"), Some("el"), Some("ru"), Some("he")] {
            for body in families {
                let work = Work {
                    metadata: WorkMetadata {
                        title: "T".into(),
                        language: lang.map(str::to_string),
                        ..Default::default()
                    },
                    tree: vec![LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "T".into(),
                        blocks: vec![
                            Block::paragraph(vec![Inline::Text(
                                "Once a binder sewed every book by hand.".into(),
                            )]),
                            Block::paragraph(vec![Inline::Text(text.clone())]),
                        ],
                        children: Vec::new(),
                    }],
                    ..Default::default()
                };
                let mut book = Project::from_work(work.clone()).volumes[0].clone();
                book.layout.font_family = body.to_string();
                let nodes = work.reading_order_nodes();
                let mut surfaces: Vec<Vec<&str>> = vec![vec![body]];
                surfaces.extend(families.iter().map(|&face| vec![face, body]));
                for primaries in &surfaces {
                    for (label, reg) in &registries {
                        let stack = super::resolve_volume_font_stack(
                            &super::FontScanText::new(
                                &work,
                                &work.resolved_titles(),
                                &BTreeMap::new(),
                                true,
                                super::SceneArtwork::Prepared(&Default::default()),
                                &work.whole_work_chapter_numbers(),
                            ),
                            &book,
                            &nodes,
                            Some(reg),
                            &[],
                        );
                        let emitted =
                            families_in_font_expr(&super::build_font_list_expr_with_extras(
                                primaries,
                                lang,
                                Some(reg),
                                &stack.ext_b_chars,
                                &stack.extra_script_fallbacks,
                            ));
                        let mut lists = vec![("font list", emitted)];
                        // A right-to-left book sets no drop cap before a left-to-right initial.
                        if let [cap, _] = primaries.as_slice()
                            && book.layout.text_direction == TextDirection::Ltr
                        {
                            let mut capped = book.clone();
                            capped.layout.drop_cap = DropCapStyle::Typographic {
                                font_family: Some((*cap).to_string()),
                                lines: 3,
                                gap_mm: 2.0,
                            };
                            let markup = generate_typst_source_with_options(
                                &work,
                                &capped,
                                &nodes,
                                &HashMap::new(),
                                &BTreeMap::new(),
                                true,
                                Some(reg),
                                &BTreeSet::new(),
                                false,
                                &work.whole_work_chapter_numbers(),
                            )
                            .markup;
                            let cap_font = markup
                                .split_once("#quire-dropcap((letter: [")
                                .and_then(|(_, rest)| rest.split_once(", lines:"))
                                .and_then(|(cap_expr, _)| cap_expr.split_once("font: "))
                                .map(|(_, font_expr)| families_in_font_expr(font_expr))
                                .expect("the opening paragraph carries a drop cap");
                            lists.push(("drop cap", cap_font));
                        }
                        for (surface, list) in &lists {
                            for ch in samples {
                                let expected = primaries
                                    .iter()
                                    .find(|f| reg.family_has_glyph(f, ch))
                                    .copied()
                                    .unwrap_or(bundled_family.as_str());
                                let chosen = list.iter().find(|f| reg.family_has_glyph(f, ch));
                                if chosen.map(String::as_str) != Some(expected) {
                                    mismatches.push(format!(
                                        "{ch:?} in the {surface} of {primaries:?}, language \
                                         {lang:?}, {label}: set in {chosen:?}, expected \
                                         {expected:?}, list {list:?}"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        let on_host = mismatches.iter().filter(|m| m.contains("host set")).count();
        assert!(
            mismatches.is_empty(),
            "{} characters fall back to another family ({on_host} with host faces loaded), \
             first of them:\n{}",
            mismatches.len(),
            mismatches
                .iter()
                .filter(|m| m.contains("host set"))
                .take(6)
                .chain(
                    mismatches
                        .iter()
                        .filter(|m| !m.contains("host set"))
                        .take(2)
                )
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    fn plain_english_project() -> Project {
        let work = Work {
            metadata: WorkMetadata {
                title: "A Plain Book".into(),
                authors: vec!["Jane Binder".into()],
                language: Some("en".into()),
                identifier: None,
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Plain English prose.".into(),
                )])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        Project::from_work(work)
    }

    #[test]
    fn cjk_script_detector_covers_bmp_extensions_kana_extended_and_hangul_jamo_extended() {
        for non_cjk in [
            "Plain ASCII prose and digits 12345.",
            "Café résumé naïve über Straße — déjà vu",
            "Ελληνικά и кириллица",
            "العربية و עברית और हिन्दी ไทย বাংলা",
        ] {
            assert!(
                !super::str_contains_cjk(non_cjk),
                "non-CJK string falsely matched: {non_cjk:?}"
            );
        }
        for (label, sample) in [
            ("Japanese Kanji + Kana", "日本語の小説"),
            ("Hiragana", "ひらがな"),
            ("Katakana", "カタカナ"),
            ("Chinese BMP", "中文排版測試"),
            ("Korean Hangul Syllables", "한국어 소설"),
            ("Hangul Jamo Extended-A", "jamo \u{A960} ext-a"),
            ("Hangul Jamo Extended-B", "jamo \u{D7B0} ext-b"),
            ("Kana Extended", "hentaigana \u{1B001} kana"),
            ("CJK Ext-B", "ext-b \u{20000} test"),
            ("CJK Ext-G", "ext-g \u{30000} test"),
            ("CJK Ext-H", "ext-h \u{323AF} test"),
        ] {
            assert!(
                super::str_contains_cjk(sample),
                "{label} failed to match: {sample:?}"
            );
        }
    }

    #[test]
    fn font_family_hints_cjk_matches_cjk_families_without_matching_latin_gothic() {
        for cjk_font in [
            "Noto Serif CJK JP",
            "Noto Sans CJK SC",
            "Hiragino Mincho ProN",
            "Yu Mincho",
            "SimSun",
            "MS Mincho",
            "Malgun Gothic",
            "Apple SD Gothic Neo",
            "HanaMinB",
            "Plangothic P2",
            "BabelStone Han",
            "IPAmjMincho",
            "Jigmo2",
            "源ノ明朝",
        ] {
            assert!(
                super::font_family_hints_cjk(cjk_font),
                "expected CJK hint for {cjk_font:?}"
            );
        }
        for non_cjk_font in [
            "",
            "Liberation Serif",
            "DejaVu Serif",
            "Georgia",
            "Century Gothic",
            "Franklin Gothic",
            "Noto Naskh Arabic",
            "Noto Serif Hebrew",
            "Noto Serif Devanagari",
        ] {
            assert!(
                !super::font_family_hints_cjk(non_cjk_font),
                "unexpected CJK hint for {non_cjk_font:?}"
            );
        }
    }

    #[test]
    fn project_needs_cjk_fonts_scans_every_rendered_chrome_font_and_caption_override_field() {
        let base = plain_english_project();
        assert!(!super::project_needs_cjk_fonts(&base));

        let check_mutation = |label: &str, mutate: fn(&mut Project)| {
            let mut proj = plain_english_project();
            mutate(&mut proj);
            assert!(
                super::project_needs_cjk_fonts(&proj),
                "project_needs_cjk_fonts missed field: {label}"
            );
        };

        check_mutation("metadata.language", |p| {
            p.work_mut().unwrap().metadata.language = Some("ja-JP".into());
        });
        check_mutation("metadata.title", |p| {
            p.work_mut().unwrap().metadata.title = "書名".into();
        });
        check_mutation("metadata.authors", |p| {
            p.work_mut().unwrap().metadata.authors = vec!["夏目漱石".into()];
        });
        check_mutation("volume.title", |p| {
            p.volumes[0].title = "第一巻".into();
        });
        check_mutation("volume.subtitle", |p| {
            p.volumes[0].subtitle = Some("上巻".into());
        });
        check_mutation("volume.author_line", |p| {
            p.volumes[0].author_line = Some("著者".into());
        });
        check_mutation("toc.title", |p| {
            p.volumes[0].toc.title = "目次".into();
        });
        check_mutation("layout.font_family", |p| {
            p.volumes[0].layout.font_family = "Noto Serif CJK JP".into();
        });
        check_mutation("layout.chapter_heading_font", |p| {
            p.volumes[0].layout.chapter_heading_font = Some("Yu Mincho".into());
        });
        check_mutation("layout.language", |p| {
            p.volumes[0].layout.language = Some("zh-Hant".into());
        });
        check_mutation("layout.monospace_font", |p| {
            p.volumes[0].layout.monospace_font = Some("Noto Sans CJK SC".into());
        });
        check_mutation("layout.drop_cap.font_family", |p| {
            p.volumes[0].layout.drop_cap = DropCapStyle::Typographic {
                font_family: Some("Hiragino Mincho ProN".into()),
                lines: 3,
                gap_mm: 2.0,
            };
        });
        check_mutation("layout.chapter_label_text", |p| {
            p.volumes[0].layout.chapter_label_text = Some("第".into());
        });
        check_mutation("layout.scene_break_glyph", |p| {
            p.volumes[0].layout.scene_break_glyph = "◆ 漢 ◆".into();
        });
        check_mutation("layout.end_page_title", |p| {
            p.volumes[0].layout.end_page_title = Some("完".into());
        });
        check_mutation("layout.end_page_subtitle", |p| {
            p.volumes[0].layout.end_page_subtitle = Some("奥付".into());
        });
        check_mutation("added_pages.name", |p| {
            p.volumes[0]
                .layout
                .added_pages
                .push(crate::model::AddedPage {
                    id: "ded1".into(),
                    kind: crate::model::AddedPageKind::Dedication,
                    position: crate::model::AddedPagePosition::AfterTitle,
                    starts_on: crate::model::AddedPageStart::Recto,
                    name: "献辞".into(),
                    heading: None,
                    text: None,
                    source: None,
                    asset_id: None,
                    framing: Default::default(),
                    list_in_contents: false,
                    enabled: true,
                });
        });
        check_mutation("image_overrides.caption_override", |p| {
            p.image_overrides.insert(
                crate::model::AssetId("fig1".into()),
                crate::model::ImageSpec {
                    caption_override: Some("図1 挿絵".into()),
                    ..Default::default()
                },
            );
        });
        check_mutation("image_overrides.occurrence_caption_overrides", |p| {
            let mut spec = crate::model::ImageSpec::default();
            spec.occurrence_caption_overrides
                .insert("1:0".into(), "插图说明".into());
            p.image_overrides
                .insert(crate::model::AssetId("fig2".into()), spec);
        });
        check_mutation("tree.block.ext_g", |p| {
            p.work_mut().unwrap().tree[0]
                .blocks
                .push(Block::paragraph(vec![Inline::Text(
                    "Ext-G \u{30000}".into(),
                )]));
        });
    }

    #[test]
    fn typography_patch_and_preset_json_helpers_detect_cjk_text_and_fonts() {
        let plain_patch = crate::session::TypographyPatch::default();
        assert!(!super::typography_patch_needs_cjk_fonts(&plain_patch));

        let text_patch = crate::session::TypographyPatch {
            end_page_title: Some(Some("終章".into())),
            ..Default::default()
        };
        assert!(super::typography_patch_needs_cjk_fonts(&text_patch));

        let toc_patch = crate::session::TypographyPatch {
            toc: Some(crate::session::TocPatch {
                title: Some("目次".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(super::typography_patch_needs_cjk_fonts(&toc_patch));

        let label_patch = crate::session::TypographyPatch {
            chapter_label_text: Some(Some("第".into())),
            ..Default::default()
        };
        assert!(super::typography_patch_needs_cjk_fonts(&label_patch));

        let font_patch = crate::session::TypographyPatch {
            font_family: Some("Noto Serif CJK JP".into()),
            ..Default::default()
        };
        assert!(super::typography_patch_needs_cjk_fonts(&font_patch));

        let cjk_preset = r#"{
            "schema_version": 1,
            "name": "Japanese Book",
            "layout": { "font_family": "Noto Serif CJK JP" },
            "toc": { "title": "Contents" }
        }"#;
        let (fams, hints_cjk) = super::preset_json_cjk_requirements(cjk_preset);
        assert!(fams.iter().any(|f| f == "Noto Serif CJK JP"));
        assert!(hints_cjk);

        let cjk_chrome_preset = r#"{
            "schema_version": 1,
            "name": "Chrome Preset",
            "layout": { "font_family": "Liberation Serif", "chapter_label_text": "第" },
            "toc": { "title": "Contents" }
        }"#;
        let (fams2, hints_cjk2) = super::preset_json_cjk_requirements(cjk_chrome_preset);
        assert_eq!(fams2, vec!["Liberation Serif"]);
        assert!(hints_cjk2);

        let latin_preset = r#"{
            "schema_version": 1,
            "name": "Latin Preset",
            "layout": { "font_family": "Liberation Serif" },
            "toc": { "title": "Contents" }
        }"#;
        let (fams3, hints_cjk3) = super::preset_json_cjk_requirements(latin_preset);
        assert_eq!(fams3, vec!["Liberation Serif"]);
        assert!(!hints_cjk3);
    }
}
