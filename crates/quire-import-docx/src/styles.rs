use std::borrow::Cow;
use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::export::docx::style_names::{
    CONTENTS_ENTRIES, StyleName, divider_style_kind, is_contents_entry_style,
    is_contents_title_style, is_generated_style, word_contents_level,
};
use quire_core::importer::budget::{ImportContentBudget, format_bounded_display};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{NodeKind, TextAlign};
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::numbering::{MAX_ILVL, MAX_NUM_ID_BYTES};
use crate::opc::{
    attr_id, attr_id_trimmed, attr_start, attr_value_trimmed_capped, local_name, skip_subtree,
};

/// Maximum `w:basedOn` style inheritance hops followed before breaking cleanly (`L5`).
const MAX_BASED_ON_DEPTH: usize = 16;
/// Maximum style definitions retained from `word/styles.xml` (`L8`).
const MAX_STYLES: usize = 4_096;
/// Longest style ID kept, in UTF-8 bytes (`w:styleId` / `w:basedOn` / `w:pStyle` / `w:rStyle`).
pub(crate) const MAX_STYLE_ID_BYTES: usize = 256;
/// Maximum UTF-8 bytes retained for a style display name (`w:name`).
const MAX_STYLE_NAME_BYTES: usize = 256;
/// Maximum UTF-8 bytes retained for a BCP-47 language tag (`w:lang`).
const MAX_LANG_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleType {
    Paragraph,
    Character,
    /// A list style, which names the `w:num` that has its levels.
    Numbering,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VertAlign {
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawJc {
    Left,
    Start,
    Center,
    Right,
    End,
    Both,
    Distribute,
}

impl RawJc {
    pub(crate) fn parse(val: &str) -> Option<Self> {
        match val.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "start" => Some(Self::Start),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            "end" => Some(Self::End),
            "both" => Some(Self::Both),
            "distribute" | "thaidistribute" | "lowkashida" | "mediumkashida" | "highkashida" => {
                Some(Self::Distribute)
            }
            _ => None,
        }
    }

    pub(crate) fn to_text_align(self, is_rtl: bool) -> Option<TextAlign> {
        match self {
            Self::Center => Some(TextAlign::Center),
            Self::Left => Some(TextAlign::Left),
            Self::Right => Some(TextAlign::Right),
            Self::Start => Some(if is_rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            }),
            Self::End => Some(if is_rtl {
                TextAlign::Left
            } else {
                TextAlign::Right
            }),
            Self::Both | Self::Distribute => None,
        }
    }
}

/// Quire local-evidence paragraph style classification (checked BEFORE heuristic heading inference).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuireStyle {
    Container(NodeKind),
    Leaf(NodeKind),
    Subheading(u8),
    SceneBreak,
    LiteralParagraph,
    LiteralListItem,
    Align(TextAlign),
}

/// What a paragraph of this style is in a file that Quire wrote.
fn quire_style_of(id: &str, name: StyleName<'_>) -> Option<QuireStyle> {
    divider_style_kind(id, name)
        .map(QuireStyle::Leaf)
        .or_else(|| classify_quire_style(id))
        .or_else(|| match name {
            StyleName::Whole(name) => classify_quire_style(name),
            StyleName::Unnamed | StyleName::Unknown => None,
        })
}

fn classify_quire_style(raw: &str) -> Option<QuireStyle> {
    let mut buf = [0u8; 32];
    let norm = normalize_style_key_buf(raw, &mut buf)?;
    match norm {
        "quirebook" => Some(QuireStyle::Container(NodeKind::Book)),
        "quirevolume" => Some(QuireStyle::Container(NodeKind::Volume)),
        "quirepart" => Some(QuireStyle::Container(NodeKind::Part)),
        "quirefrontmatter" => Some(QuireStyle::Leaf(NodeKind::FrontMatter)),
        "quirechapter" => Some(QuireStyle::Leaf(NodeKind::Chapter)),
        "quirebackmatter" => Some(QuireStyle::Leaf(NodeKind::BackMatter)),
        "quireheading2" => Some(QuireStyle::Subheading(2)),
        "quireheading3" => Some(QuireStyle::Subheading(3)),
        "quireheading4" => Some(QuireStyle::Subheading(4)),
        "quireheading5" => Some(QuireStyle::Subheading(5)),
        "quireheading6" => Some(QuireStyle::Subheading(6)),
        "quirescenebreak" => Some(QuireStyle::SceneBreak),
        "quireliteralparagraph" => Some(QuireStyle::LiteralParagraph),
        "quireliterallistitem" => Some(QuireStyle::LiteralListItem),
        "quirealignleft" => Some(QuireStyle::Align(TextAlign::Left)),
        "quirealigncenter" => Some(QuireStyle::Align(TextAlign::Center)),
        "quirealignright" => Some(QuireStyle::Align(TextAlign::Right)),
        _ => None,
    }
}

fn normalize_style_key_buf<'a>(raw: &str, buf: &'a mut [u8; 32]) -> Option<&'a str> {
    let mut len = 0usize;
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() {
            if len >= buf.len() {
                return None;
            }
            buf[len] = b.to_ascii_lowercase();
            len += 1;
        }
    }
    std::str::from_utf8(&buf[..len]).ok()
}

/// Parses an OOXML boolean toggle element (`<w:b/>` => `true`, `<w:b w:val="0"/>` => `false`).
pub(crate) fn parse_ooxml_bool(val: Option<&str>) -> bool {
    match val.map(str::trim) {
        None | Some("") => true,
        Some(v) => !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "off"),
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct RawRunProps {
    pub(crate) bold: Option<bool>,
    pub(crate) bold_cs: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) italic_cs: Option<bool>,
    pub(crate) strike: Option<bool>,
    pub(crate) vanish: Option<bool>,
    pub(crate) caps: Option<bool>,
    pub(crate) vert_align: Option<VertAlign>,
    pub(crate) rtl: Option<bool>,
    pub(crate) lang: Option<String>,
}

impl RawRunProps {
    pub(crate) fn is_empty(&self) -> bool {
        self.bold.is_none()
            && self.bold_cs.is_none()
            && self.italic.is_none()
            && self.italic_cs.is_none()
            && self.strike.is_none()
            && self.vanish.is_none()
            && self.caps.is_none()
            && self.vert_align.is_none()
            && self.rtl.is_none()
            && self.lang.is_none()
    }

    pub(crate) fn merge_from(&mut self, child: &RawRunProps) {
        if child.bold.is_some() {
            self.bold = child.bold;
        }
        if child.bold_cs.is_some() {
            self.bold_cs = child.bold_cs;
        }
        if child.italic.is_some() {
            self.italic = child.italic;
        }
        if child.italic_cs.is_some() {
            self.italic_cs = child.italic_cs;
        }
        if child.strike.is_some() {
            self.strike = child.strike;
        }
        if child.vanish.is_some() {
            self.vanish = child.vanish;
        }
        if child.caps.is_some() {
            self.caps = child.caps;
        }
        if child.vert_align.is_some() {
            self.vert_align = child.vert_align;
        }
        if child.rtl.is_some() {
            self.rtl = child.rtl;
        }
        if child.lang.is_some() {
            self.lang = child.lang.clone();
        }
    }

    pub(crate) fn effective_bold(&self) -> bool {
        if self.rtl == Some(true) {
            self.bold_cs.or(self.bold).unwrap_or(false)
        } else {
            self.bold.unwrap_or(false)
        }
    }

    pub(crate) fn effective_italic(&self) -> bool {
        if self.rtl == Some(true) {
            self.italic_cs.or(self.italic).unwrap_or(false)
        } else {
            self.italic.unwrap_or(false)
        }
    }

    pub(crate) fn apply_child_tag(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let loc = local_name(e.name().into_inner());
        match loc {
            b"b" => {
                self.bold = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"bCs" => {
                self.bold_cs = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"i" => {
                self.italic = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"iCs" => {
                self.italic_cs = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"strike" | b"dstrike" => {
                self.strike = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"vanish" => {
                // Note: `w:webHidden` is intentionally NOT matched here because ECMA-376 prints it.
                self.vanish = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"caps" | b"smallCaps" => {
                self.caps = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"rtl" => {
                self.rtl = Some(parse_ooxml_bool(
                    attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
                ));
            }
            b"vertAlign" => {
                if let Some(v) = attr_value_trimmed_capped(e, b"val", 32)? {
                    self.vert_align = match v.to_ascii_lowercase().as_str() {
                        "superscript" => Some(VertAlign::Superscript),
                        "subscript" => Some(VertAlign::Subscript),
                        _ => Some(VertAlign::Baseline),
                    };
                }
            }
            b"lang" => {
                let mut candidate =
                    attr_value_trimmed_capped(e, b"val", MAX_LANG_BYTES)?.filter(|s| !s.is_empty());
                if candidate.is_none() {
                    candidate = attr_value_trimmed_capped(e, b"bidi", MAX_LANG_BYTES)?
                        .filter(|s| !s.is_empty());
                }
                if candidate.is_none() {
                    candidate = attr_value_trimmed_capped(e, b"eastAsia", MAX_LANG_BYTES)?
                        .filter(|s| !s.is_empty());
                }
                if let Some(l) = candidate {
                    self.lang = Some(l);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct RawParagraphProps {
    pub(crate) outline_lvl: Option<u8>,
    pub(crate) num_id: Option<String>,
    pub(crate) ilvl: Option<u8>,
    pub(crate) jc: Option<RawJc>,
    pub(crate) ind_left: Option<i32>,
    pub(crate) ind_right: Option<i32>,
    pub(crate) has_left_border: Option<bool>,
    pub(crate) has_horiz_border: Option<bool>,
    pub(crate) bidi: Option<bool>,
    pub(crate) r_pr: RawRunProps,
}

impl RawParagraphProps {
    pub(crate) fn is_empty(&self) -> bool {
        self.outline_lvl.is_none()
            && self.num_id.is_none()
            && self.ilvl.is_none()
            && self.jc.is_none()
            && self.ind_left.is_none()
            && self.ind_right.is_none()
            && self.has_left_border.is_none()
            && self.has_horiz_border.is_none()
            && self.bidi.is_none()
            && self.r_pr.is_empty()
    }

    pub(crate) fn merge_from(&mut self, child: &RawParagraphProps) {
        if child.outline_lvl.is_some() {
            self.outline_lvl = child.outline_lvl;
        }
        if child.num_id.is_some() {
            self.num_id = child.num_id.clone();
        }
        if child.ilvl.is_some() {
            self.ilvl = child.ilvl;
        }
        if child.jc.is_some() {
            self.jc = child.jc;
        }
        if child.ind_left.is_some() {
            self.ind_left = child.ind_left;
        }
        if child.ind_right.is_some() {
            self.ind_right = child.ind_right;
        }
        if child.has_left_border.is_some() {
            self.has_left_border = child.has_left_border;
        }
        if child.has_horiz_border.is_some() {
            self.has_horiz_border = child.has_horiz_border;
        }
        if child.bidi.is_some() {
            self.bidi = child.bidi;
        }
        self.r_pr.merge_from(&child.r_pr);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RawStyle {
    pub(crate) style_id: String,
    /// The name, or the start of one that is longer than `MAX_STYLE_NAME_BYTES`.
    name: String,
    is_name_cut: bool,
    pub(crate) style_type: StyleType,
    pub(crate) based_on: Option<String>,
    pub(crate) p_pr: RawParagraphProps,
}

impl RawStyle {
    fn known_name(&self) -> StyleName<'_> {
        if self.is_name_cut {
            StyleName::Unknown
        } else {
            StyleName::whole(&self.name)
        }
    }

    fn own_quire_style(&self) -> Option<QuireStyle> {
        quire_style_of(&self.style_id, self.known_name())
    }
}

/// Whose text a paragraph holds, by its style.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParagraphKind {
    #[default]
    Manuscript,
    /// The book layout added it around the manuscript.
    Generated { is_contents_title: bool },
    /// Word sets the lines of any contents list like this: those of a list that Quire generated,
    /// and those of the writer.
    ContentsEntry,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ResolvedParagraphStyle {
    pub(crate) p_pr: RawParagraphProps,
    pub(crate) quire_style: Option<QuireStyle>,
    pub(crate) heading_name_level: Option<u8>,
    pub(crate) is_title: bool,
    pub(crate) is_subtitle: bool,
    pub(crate) is_quote: bool,
    pub(crate) is_caption: bool,
    /// A code style (`Source Code` as pandoc writes it, `HTML Preformatted`, `Code`): the
    /// paragraph is preformatted text.
    pub(crate) is_code: bool,
}

impl ResolvedParagraphStyle {
    /// Whether the style itself says that a paragraph belongs to the manuscript, even one without
    /// words: an untitled chapter keeps an empty title.
    pub(crate) fn names_manuscript_part(&self) -> bool {
        self.quire_style.is_some() || self.heading_name_level.is_some()
    }
}

#[derive(Debug, Default)]
pub(crate) struct StyleSheet {
    pub(crate) doc_default_p_pr: RawParagraphProps,
    pub(crate) doc_default_r_pr: RawRunProps,
    pub(crate) default_para_style_id: Option<String>,
    pub(crate) styles: HashMap<String, RawStyle>,
    /// The file defines more styles than `MAX_STYLES`, and `styles` holds only the first ones.
    is_capped: bool,
    /// The levels of Word's own contents styles that the file defines past `MAX_STYLES`, each under
    /// the ID and the name that Word gives it.
    contents_past_limit: [bool; CONTENTS_ENTRIES.len()],
    doc_default_resolved_para: ResolvedParagraphStyle,
    resolved_paragraphs: HashMap<String, ResolvedParagraphStyle>,
    resolved_characters: HashMap<String, RawRunProps>,
    empty_r_pr: RawRunProps,
}

impl StyleSheet {
    /// Precomputes O(1) resolved paragraph and character styles for every parsed style definition
    /// while safely handling inheritance cycles and depth cap 16.
    pub(crate) fn finalize(&mut self) {
        let mut base_para = ResolvedParagraphStyle {
            p_pr: self.doc_default_p_pr.clone(),
            ..ResolvedParagraphStyle::default()
        };
        base_para.p_pr.r_pr.merge_from(&self.doc_default_r_pr);
        self.doc_default_resolved_para = base_para;

        let mut resolved_paragraphs = HashMap::with_capacity(self.styles.len());
        let mut resolved_characters = HashMap::new();
        for id in self.styles.keys() {
            let para = self.compute_paragraph_style(id);
            resolved_paragraphs.insert(id.clone(), para);
            let char_r_pr = self.compute_character_r_pr(id);
            if !char_r_pr.is_empty() {
                resolved_characters.insert(id.clone(), char_r_pr);
            }
        }
        self.resolved_paragraphs = resolved_paragraphs;
        self.resolved_characters = resolved_characters;
    }

    fn compute_paragraph_style(&self, target_id: &str) -> ResolvedParagraphStyle {
        let mut out = self.doc_default_resolved_para.clone();
        out.quire_style = quire_style_of(target_id, self.name_of(target_id));
        apply_style_name_roles(target_id, &mut out);

        for style in self.collect_chain(target_id) {
            let own_quire_style = style.own_quire_style();
            let (inherited_caps, inherited_jc) = (out.p_pr.r_pr.caps, out.p_pr.jc);
            out.p_pr.merge_from(&style.p_pr);
            // The case and the alignment that a Quire title style sets are settings of the book.
            // Any other style that sets them, also a style based on a title, has them from the
            // writer.
            if matches!(
                own_quire_style,
                Some(QuireStyle::Container(_) | QuireStyle::Leaf(_))
            ) {
                out.p_pr.r_pr.caps = inherited_caps;
                out.p_pr.jc = inherited_jc;
            }
            out.quire_style = out.quire_style.or(own_quire_style);
            apply_style_name_roles(&style.style_id, &mut out);
            apply_style_name_roles(&style.name, &mut out);
        }
        out
    }

    fn compute_character_r_pr(&self, style_id: &str) -> RawRunProps {
        let mut out = RawRunProps::default();
        for style in self.collect_chain(style_id) {
            out.merge_from(&style.p_pr.r_pr);
        }
        out
    }

    /// Resolves paragraph properties and semantic roles in O(1) via the precomputed table,
    /// borrowing `&ResolvedParagraphStyle` with zero heap clones for every known style.
    pub(crate) fn resolve_paragraph(
        &self,
        style_id: Option<&str>,
    ) -> Cow<'_, ResolvedParagraphStyle> {
        let effective_id = style_id.or(self.default_para_style_id.as_deref());
        let Some(target_id) = effective_id else {
            return Cow::Borrowed(&self.doc_default_resolved_para);
        };
        if let Some(resolved) = self.resolved_paragraphs.get(target_id) {
            return Cow::Borrowed(resolved);
        }

        // Direct style-ID classification when `styles.xml` was stripped or omits `target_id`.
        let qs = quire_style_of(target_id, self.name_of(target_id));
        let has_name_role = style_name_has_role(target_id);
        if qs.is_none() && !has_name_role {
            return Cow::Borrowed(&self.doc_default_resolved_para);
        }
        let mut out = self.doc_default_resolved_para.clone();
        if qs.is_some() {
            out.quire_style = qs;
        }
        apply_style_name_roles(target_id, &mut out);
        Cow::Owned(out)
    }

    /// Whose text a paragraph of the style holds. A style that is only based on a generated one is
    /// one the writer made, and its text is the writer's.
    pub(crate) fn paragraph_kind(&self, style_id: &str) -> ParagraphKind {
        let name = self.name_of(style_id);
        if is_generated_style(style_id, name) {
            ParagraphKind::Generated {
                is_contents_title: is_contents_title_style(style_id, name),
            }
        } else if is_contents_entry_style(style_id, name) {
            ParagraphKind::ContentsEntry
        } else {
            ParagraphKind::Manuscript
        }
    }

    fn name_of(&self, style_id: &str) -> StyleName<'_> {
        match self.styles.get(style_id) {
            Some(style) => style.known_name(),
            None if self.is_capped => match word_contents_level(style_id) {
                Some(level) if self.contents_past_limit[level] => {
                    StyleName::Whole(CONTENTS_ENTRIES[level].1)
                }
                // The file may define it past the limit, under a name of the writer's.
                _ => StyleName::Unknown,
            },
            None => StyleName::Unnamed,
        }
    }

    /// Notes a style that `styles` has no room for. The last definition of an ID counts, as it does
    /// for the styles that are kept.
    fn note_past_limit(&mut self, style: &RawStyle) {
        self.is_capped = true;
        if let Some(level) = word_contents_level(&style.style_id) {
            self.contents_past_limit[level] = style.known_name().is_word_contents(level);
        }
    }

    /// Resolves a character style's `rPr` in O(1) by borrowing the precomputed entry.
    pub(crate) fn resolve_character_r_pr(&self, style_id: &str) -> &RawRunProps {
        self.resolved_characters
            .get(style_id)
            .unwrap_or(&self.empty_r_pr)
    }

    /// The `w:numId` that a list style applies.
    pub(crate) fn list_style_num_id(&self, style_id: &str) -> Option<&str> {
        self.styles
            .get(style_id)
            .filter(|style| style.style_type == StyleType::Numbering)?;
        self.resolved_paragraphs
            .get(style_id)?
            .p_pr
            .num_id
            .as_deref()
    }

    /// Collects ancestor styles from root-most base down to `target_id` with cycle + depth-16 guard.
    pub(crate) fn collect_chain<'a>(&'a self, target_id: &str) -> Vec<&'a RawStyle> {
        let mut chain: Vec<&'a RawStyle> = Vec::new();
        let mut visited: Vec<&'a str> = Vec::with_capacity(MAX_BASED_ON_DEPTH);
        let mut cur_id = Some(target_id);
        while let Some(id) = cur_id {
            if visited.len() >= MAX_BASED_ON_DEPTH {
                break;
            }
            let Some(style) = self.styles.get(id) else {
                break;
            };
            if visited.contains(&style.style_id.as_str()) {
                break;
            }
            visited.push(style.style_id.as_str());
            chain.push(style);
            cur_id = style.based_on.as_deref();
        }
        chain.reverse();
        chain
    }
}

fn style_name_has_role(raw: &str) -> bool {
    let mut buf = [0u8; 32];
    let Some(norm) = normalize_style_key_buf(raw, &mut buf) else {
        return false;
    };
    matches!(
        norm,
        "heading1"
            | "heading2"
            | "heading3"
            | "heading4"
            | "heading5"
            | "heading6"
            | "title"
            | "subtitle"
            | "quote"
            | "intensequote"
            | "blocktext"
            | "blockquote"
            | "epigraph"
            | "citation"
            | "caption"
            | "imagecaption"
            | "figurecaption"
            | "sourcecode"
            | "htmlpreformatted"
            | "code"
    )
}

fn apply_style_name_roles(raw: &str, out: &mut ResolvedParagraphStyle) {
    let mut buf = [0u8; 32];
    let Some(norm) = normalize_style_key_buf(raw, &mut buf) else {
        return;
    };
    match norm {
        "heading1" => out.heading_name_level = Some(1),
        "heading2" => out.heading_name_level = Some(2),
        "heading3" => out.heading_name_level = Some(3),
        "heading4" => out.heading_name_level = Some(4),
        "heading5" => out.heading_name_level = Some(5),
        "heading6" => out.heading_name_level = Some(6),
        "title" => out.is_title = true,
        "subtitle" => out.is_subtitle = true,
        "quote" | "intensequote" | "blocktext" | "blockquote" | "epigraph" | "citation" => {
            out.is_quote = true;
        }
        "caption" | "imagecaption" | "figurecaption" => {
            out.is_caption = true;
        }
        "sourcecode" | "htmlpreformatted" | "code" => out.is_code = true,
        _ => {}
    }
}

/// Parses `w:pPr` children shared by `styles.xml` and `document.xml`.
pub(crate) fn apply_p_pr_tag(
    e: &BytesStart<'_>,
    in_num_pr: bool,
    in_p_bdr: bool,
    p_pr: &mut RawParagraphProps,
) -> Result<(), ImportError> {
    let loc = local_name(e.name().into_inner());
    if in_num_pr {
        match loc {
            b"numId" => {
                if let Some(v) = attr_id_trimmed(e, b"val", MAX_NUM_ID_BYTES)? {
                    p_pr.num_id = Some(v);
                }
            }
            b"ilvl" => {
                if let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
                    && let Ok(lvl) = v.parse::<u8>()
                {
                    p_pr.ilvl = Some(lvl.min(MAX_ILVL));
                }
            }
            _ => {}
        }
        return Ok(());
    }
    if in_p_bdr {
        let val = attr_value_trimmed_capped(e, b"val", 32)?.unwrap_or_default();
        let active = !val.is_empty()
            && !val.eq_ignore_ascii_case("none")
            && !val.eq_ignore_ascii_case("nil");
        match loc {
            b"left" | b"start" => p_pr.has_left_border = Some(active),
            b"top" | b"bottom" => {
                if active {
                    p_pr.has_horiz_border = Some(true);
                } else if p_pr.has_horiz_border.is_none() {
                    p_pr.has_horiz_border = Some(false);
                }
            }
            _ => {}
        }
        return Ok(());
    }

    match loc {
        b"outlineLvl" => {
            if let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
                && let Ok(lvl) = v.parse::<u8>()
            {
                p_pr.outline_lvl = Some(lvl);
            }
        }
        b"jc" => {
            if let Some(v) = attr_value_trimmed_capped(e, b"val", 32)?
                && let Some(jc) = RawJc::parse(&v)
            {
                p_pr.jc = Some(jc);
            }
        }
        b"ind" => {
            if let Some(v) = attr_value_trimmed_capped(e, b"left", 24)?
                .or(attr_value_trimmed_capped(e, b"start", 24)?)
                && let Ok(twips) = v.parse::<i32>()
            {
                p_pr.ind_left = Some(twips);
            }
            if let Some(v) = attr_value_trimmed_capped(e, b"right", 24)?
                .or(attr_value_trimmed_capped(e, b"end", 24)?)
                && let Ok(twips) = v.parse::<i32>()
            {
                p_pr.ind_right = Some(twips);
            }
        }
        b"bidi" => {
            p_pr.bidi = Some(parse_ooxml_bool(
                attr_value_trimmed_capped(e, b"val", 16)?.as_deref(),
            ));
        }
        _ => {}
    }
    Ok(())
}

/// Parses `word/styles.xml` into a [`StyleSheet`].
pub(crate) fn parse_styles_xml(
    xml: &str,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<StyleSheet, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut sheet = StyleSheet::default();
    let mut depth = 0usize;

    let mut in_doc_defaults = false;
    let mut in_r_pr_default = false;
    let mut in_p_pr_default = false;

    let mut current_style: Option<RawStyle> = None;
    let mut current_style_is_default = false;

    let mut in_p_pr = false;
    let mut in_r_pr = false;
    let mut in_num_pr = false;
    let mut in_p_bdr = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                match loc {
                    b"rPrChange" | b"pPrChange" | b"tblPrChange" | b"trPrChange"
                    | b"tcPrChange" | b"sectPrChange" => {
                        skip_subtree(&mut reader, &mut depth, part_path, content_budget)?;
                    }
                    b"docDefaults" => in_doc_defaults = true,
                    b"rPrDefault" if in_doc_defaults => in_r_pr_default = true,
                    b"pPrDefault" if in_doc_defaults => in_p_pr_default = true,
                    b"style" => {
                        let style_id = attr_id(&e, b"styleId", MAX_STYLE_ID_BYTES)?;
                        let st_type = match attr_value_trimmed_capped(&e, b"type", 32)?.as_deref() {
                            Some("paragraph") => StyleType::Paragraph,
                            Some("character") => StyleType::Character,
                            Some("numbering") => StyleType::Numbering,
                            _ => StyleType::Other,
                        };
                        current_style_is_default = attr_value_trimmed_capped(&e, b"default", 16)?
                            .as_deref()
                            .is_some_and(|v| parse_ooxml_bool(Some(v)));
                        current_style = style_id.map(|style_id| RawStyle {
                            style_id,
                            name: String::new(),
                            is_name_cut: false,
                            style_type: st_type,
                            based_on: None,
                            p_pr: RawParagraphProps::default(),
                        });
                    }
                    b"pPr" if current_style.is_some() || in_p_pr_default => {
                        in_p_pr = true;
                    }
                    b"rPr" if current_style.is_some() || in_r_pr_default || in_p_pr_default => {
                        in_r_pr = true;
                    }
                    b"numPr" if in_p_pr => in_num_pr = true,
                    b"pBdr" if in_p_pr => in_p_bdr = true,
                    _ => {
                        handle_style_leaf(
                            &e,
                            &mut sheet,
                            current_style.as_mut(),
                            in_r_pr_default,
                            in_p_pr_default,
                            in_p_pr,
                            in_r_pr,
                            in_num_pr,
                            in_p_bdr,
                        )?;
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                handle_style_leaf(
                    &e,
                    &mut sheet,
                    current_style.as_mut(),
                    in_r_pr_default,
                    in_p_pr_default,
                    in_p_pr,
                    in_r_pr,
                    in_num_pr,
                    in_p_bdr,
                )?;
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let loc = local_name(e.name().into_inner());
                match loc {
                    b"docDefaults" => {
                        in_doc_defaults = false;
                        in_r_pr_default = false;
                        in_p_pr_default = false;
                    }
                    b"rPrDefault" => in_r_pr_default = false,
                    b"pPrDefault" => in_p_pr_default = false,
                    b"numPr" => in_num_pr = false,
                    b"pBdr" => in_p_bdr = false,
                    b"pPr" => {
                        in_p_pr = false;
                        in_num_pr = false;
                        in_p_bdr = false;
                    }
                    b"rPr" => in_r_pr = false,
                    b"style" => {
                        if let Some(st) = current_style.take() {
                            if sheet.styles.contains_key(&st.style_id)
                                || sheet.styles.len() < MAX_STYLES
                            {
                                if current_style_is_default && st.style_type == StyleType::Paragraph
                                {
                                    sheet.default_para_style_id = Some(st.style_id.clone());
                                }
                                sheet.styles.insert(st.style_id.clone(), st);
                            } else {
                                sheet.note_past_limit(&st);
                            }
                        }
                        current_style_is_default = false;
                        in_p_pr = false;
                        in_r_pr = false;
                        in_num_pr = false;
                        in_p_bdr = false;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(part_path, &err)));
            }
            _ => {}
        }
    }
    sheet.finalize();
    Ok(sheet)
}

#[allow(clippy::too_many_arguments)]
fn handle_style_leaf(
    e: &BytesStart<'_>,
    sheet: &mut StyleSheet,
    current_style: Option<&mut RawStyle>,
    in_r_pr_default: bool,
    in_p_pr_default: bool,
    in_p_pr: bool,
    in_r_pr: bool,
    in_num_pr: bool,
    in_p_bdr: bool,
) -> Result<(), ImportError> {
    if let Some(st) = current_style {
        if in_r_pr {
            st.p_pr.r_pr.apply_child_tag(e)?;
        } else if in_p_pr {
            apply_p_pr_tag(e, in_num_pr, in_p_bdr, &mut st.p_pr)?;
        } else {
            match local_name(e.name().into_inner()) {
                b"name" => {
                    if let Some((name, is_whole)) = attr_start(e, b"val", MAX_STYLE_NAME_BYTES)? {
                        st.name = name;
                        st.is_name_cut = !is_whole;
                    }
                }
                b"basedOn" => {
                    if let Some(v) = attr_id(e, b"val", MAX_STYLE_ID_BYTES)? {
                        st.based_on = Some(v);
                    }
                }
                _ => {}
            }
        }
    } else if in_r_pr_default && in_r_pr {
        sheet.doc_default_r_pr.apply_child_tag(e)?;
    } else if in_p_pr_default {
        if in_r_pr {
            sheet.doc_default_p_pr.r_pr.apply_child_tag(e)?;
        } else if in_p_pr {
            apply_p_pr_tag(e, in_num_pr, in_p_bdr, &mut sheet.doc_default_p_pr)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_tracked_change_property_subtrees_in_styles_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="TrackedHeading">
    <w:name w:val="Tracked Heading"/>
    <w:pPr>
      <w:outlineLvl w:val="0"/>
      <w:pPrChange w:id="1" w:author="Editor">
        <w:pPr>
          <w:outlineLvl w:val="4"/>
          <w:jc w:val="right"/>
        </w:pPr>
      </w:pPrChange>
      <w:jc w:val="center"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:rPrChange w:id="2" w:author="Editor">
        <w:rPr>
          <w:b w:val="0"/>
          <w:vanish/>
        </w:rPr>
      </w:rPrChange>
      <w:i/>
    </w:rPr>
  </w:style>
</w:styles>"#;
        let mut budget = ImportContentBudget::new();
        let sheet = parse_styles_xml(xml, "word/styles.xml", &mut budget).expect("parse styles");
        let resolved = sheet.resolve_paragraph(Some("TrackedHeading"));
        assert_eq!(resolved.p_pr.outline_lvl, Some(0));
        assert_eq!(resolved.p_pr.jc, Some(RawJc::Center));
        assert_eq!(resolved.p_pr.r_pr.bold, Some(true));
        assert_eq!(resolved.p_pr.r_pr.italic, Some(true));
        assert_eq!(resolved.p_pr.r_pr.vanish, None);
    }
}
