//! The styles of a book layout, and the paragraphs it adds around the manuscript.

use std::fmt::Write as _;

use super::super::style_names::{CONTENTS_TITLE_STYLE, GENERATED_STYLE_PREFIX};
use super::super::{DocxBuildCtx, PageSetup, push_xml_text, run_fonts_xml};
use super::{Edition, twips};
use crate::error::SessionError;
use crate::model::bounds::{
    CHAPTER_AFTER_SPACE_MAX_MM, CHAPTER_AFTER_SPACE_MIN_MM, CHAPTER_TITLE_TRACKING_MAX_EM,
    CHAPTER_TITLE_TRACKING_MIN_EM, RUNNING_HEAD_SIZE_MAX_PT, RUNNING_HEAD_SIZE_MIN_PT,
};
use crate::model::{ChapterHeadingStyle, LayoutSpec, TextCase, TocStyle};
use crate::typeset::markup::{FOLIO_SIZE_PT, divider_title_size_pt, heading_title_size_pt};

// The importer knows a style of a paragraph that is not in the manuscript by
// `GENERATED_STYLE_PREFIX`.
pub(super) const TITLE: &str = "QuireGeneratedTitle";
pub(super) const SUBTITLE: &str = "QuireGeneratedSubtitle";
pub(super) const AUTHOR: &str = "QuireGeneratedAuthor";
pub(super) const TOC: &str = CONTENTS_TITLE_STYLE;
pub(super) const ADDED: &str = "QuireGeneratedAdded";
pub(super) const END: &str = "QuireGeneratedEnd";
pub(super) const END_SUBTITLE: &str = "QuireGeneratedEndSubtitle";
pub(super) const LABEL: &str = "QuireGeneratedLabel";
/// The printed title of a chapter, or of a container, that has none of its own.
pub(super) const UNTITLED_CHAPTER: &str = "QuireGeneratedHeading";
pub(super) const UNTITLED_DIVIDER: &str = "QuireGeneratedDivider";
pub(super) const RULE: &str = "QuireGeneratedRule";
pub(super) const ART: &str = "QuireGeneratedArt";
pub(super) const HEADER: &str = "QuireGeneratedHeader";
pub(super) const FOLIO: &str = "QuireGeneratedFolio";
/// The titles of nodes that are chapters in the file and open with a page of their own.
pub(super) const FRONT_MATTER_DIVIDER: &str = "QuireFrontMatterDivider";
pub(super) const CHAPTER_DIVIDER: &str = "QuireChapterDivider";
pub(super) const BACK_MATTER_DIVIDER: &str = "QuireBackMatterDivider";
/// An empty paragraph that ends a section which has no paragraph of its own to end it.
pub(super) const PAGE_BREAK: &str = "QuireGeneratedPageBreak";

const BASE: &str = GENERATED_STYLE_PREFIX;

/// A line too low to see or to push anything to another page.
pub(super) const COLLAPSED_LINE: &str = "w:line=\"20\" w:lineRule=\"exact\"";

/// The styles that replace the title styles of the clean manuscript, and the ones it lacks.
pub(in crate::export::docx) struct BookStyles {
    pub(in crate::export::docx) titles: String,
    pub(in crate::export::docx) generated: String,
}

/// Run formatting, in a style or on a run.
#[derive(Clone, Default)]
pub(super) struct RunLook {
    /// A `w:rFonts` element.
    pub(super) fonts: String,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) case: TextCase,
    /// Six hex digits.
    pub(super) color: Option<String>,
    pub(super) tracking_em: f64,
    pub(super) size_pt: Option<f64>,
    pub(super) rtl: bool,
}

impl RunLook {
    pub(super) fn sized(size_pt: f64) -> Self {
        Self {
            size_pt: Some(size_pt),
            ..Self::default()
        }
    }

    /// The `w:rPr`, with its children in the order of ECMA-376 CT_RPr, or nothing.
    pub(super) fn xml(&self) -> String {
        let mut out = self.fonts.clone();
        if self.bold {
            out.push_str("<w:b/><w:bCs/>");
        }
        if self.italic {
            out.push_str("<w:i/><w:iCs/>");
        }
        // The case is a way to print the words, so the words themselves stay as written.
        match self.case {
            TextCase::AsWritten => {}
            TextCase::Uppercase => out.push_str("<w:caps/>"),
            TextCase::SmallCaps => out.push_str("<w:smallCaps/>"),
        }
        if let Some(color) = &self.color {
            let _ = write!(out, "<w:color w:val=\"{color}\"/>");
        }
        if let Some(size) = self.size_pt {
            let tracking = (self.tracking_em * size * 20.0).round() as u32;
            if tracking > 0 {
                let _ = write!(out, "<w:spacing w:val=\"{tracking}\"/>");
            }
            let half_pt = (size * 2.0).round() as u32;
            let _ = write!(
                out,
                "<w:sz w:val=\"{half_pt}\"/><w:szCs w:val=\"{half_pt}\"/>"
            );
        }
        if self.rtl {
            out.push_str("<w:rtl/>");
        }
        if out.is_empty() {
            out
        } else {
            format!("<w:rPr>{out}</w:rPr>")
        }
    }
}

/// Space above and below a paragraph, in twips. `None` leaves it to the style.
#[derive(Clone, Copy, Default)]
pub(super) struct Space {
    pub(super) before: Option<u32>,
    pub(super) after: Option<u32>,
}

impl Space {
    pub(super) fn xml(self) -> String {
        let mut attrs = String::new();
        if let Some(before) = self.before {
            let _ = write!(attrs, " w:before=\"{before}\"");
        }
        if let Some(after) = self.after {
            let _ = write!(attrs, " w:after=\"{after}\"");
        }
        if attrs.is_empty() {
            attrs
        } else {
            format!("<w:spacing{attrs}/>")
        }
    }
}

/// A paragraph the book layout adds. The importer leaves it out.
#[derive(Default)]
pub(super) struct Generated<'s> {
    pub(super) style: &'s str,
    pub(super) opens_page: bool,
    pub(super) space: Space,
    /// Indents from the left and the right margin, in twips.
    pub(super) indent: Option<(u32, u32)>,
    /// `w:jc`, where the style's own does not do.
    pub(super) align: Option<&'static str>,
    pub(super) outline_level: Option<usize>,
    pub(super) look: RunLook,
}

impl DocxBuildCtx<'_> {
    /// Adds `para` with `content`, its runs.
    pub(super) fn emit_generated_runs(
        &mut self,
        para: &Generated<'_>,
        content: &str,
    ) -> Result<(), SessionError> {
        let before = self.body_xml.len();
        let out = &mut self.body_xml;
        let _ = write!(out, "<w:p><w:pPr><w:pStyle w:val=\"{}\"/>", para.style);
        if para.opens_page {
            out.push_str("<w:pageBreakBefore/>");
        }
        if self.is_rtl {
            out.push_str("<w:bidi/>");
        }
        out.push_str(&para.space.xml());
        if let Some((left, right)) = para.indent {
            let _ = write!(
                out,
                "<w:ind w:left=\"{left}\" w:right=\"{right}\" w:firstLine=\"0\"/>"
            );
        }
        if let Some(align) = para.align {
            let _ = write!(out, "<w:jc w:val=\"{align}\"/>");
        }
        if let Some(level) = para.outline_level {
            let _ = write!(out, "<w:outlineLvl w:val=\"{level}\"/>");
        }
        out.push_str("</w:pPr>");
        out.push_str(content);
        out.push_str("</w:p>\n");
        self.check_xml_growth(before)
    }

    /// Adds `para` with `text`, whose line breaks stay in the one paragraph.
    pub(super) fn emit_generated(
        &mut self,
        para: &Generated<'_>,
        text: &str,
    ) -> Result<(), SessionError> {
        let look = RunLook {
            rtl: self.is_rtl,
            ..para.look.clone()
        };
        self.emit_generated_runs(para, &text_runs(text, &look.xml()))
    }
}

pub(super) fn text_runs(text: &str, r_pr: &str) -> String {
    let mut out = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<w:r><w:br/></w:r>");
        }
        if !line.is_empty() {
            let _ = write!(out, "<w:r>{r_pr}<w:t xml:space=\"preserve\">");
            push_xml_text(&mut out, line);
            out.push_str("</w:t></w:r>");
        }
    }
    out
}

/// The accent as six hex digits, where the book sets one and prints `target` in it.
pub(super) fn accent(layout: &LayoutSpec, target: bool) -> Option<String> {
    let color = layout.accent_color().filter(|_| target)?;
    Some(color.trim_start_matches('#').to_string())
}

/// The space a chapter opens with on a page of its own, and the space under its title.
pub(super) fn chapter_space(layout: &LayoutSpec) -> (u32, u32) {
    let after = layout
        .chapter_after_space_mm
        .clamp(CHAPTER_AFTER_SPACE_MIN_MM, CHAPTER_AFTER_SPACE_MAX_MM);
    (twips(layout.chapter_top_space_mm.max(0.0)), twips(after))
}

struct Style<'s> {
    id: &'s str,
    name: &'s str,
    based_on: &'s str,
    /// Children of `w:pPr`, in the order of ECMA-376 CT_PPr.
    p_pr: String,
    look: RunLook,
}

impl Style<'_> {
    fn write(&self, out: &mut String) {
        // Text typed after one of these paragraphs belongs to the manuscript.
        let _ = writeln!(
            out,
            "<w:style w:type=\"paragraph\" w:styleId=\"{}\">\
             <w:name w:val=\"{}\"/><w:basedOn w:val=\"{}\"/><w:next w:val=\"Normal\"/>\
             <w:pPr>{}</w:pPr>{}</w:style>",
            self.id,
            self.name,
            self.based_on,
            self.p_pr,
            self.look.xml()
        );
    }
}

impl BookStyles {
    pub(super) fn new(layout: &LayoutSpec, edition: &Edition<'_>) -> Self {
        let title_fonts = run_fonts_xml(layout.chapter_heading_font.as_deref().unwrap_or_default());
        let heading_color = accent(layout, layout.accent_targets.headings);
        let tracking = |em: f64| if edition.zero_tracking { 0.0 } else { em };
        let title_tracking = layout
            .chapter_title_tracking_em
            .clamp(CHAPTER_TITLE_TRACKING_MIN_EM, CHAPTER_TITLE_TRACKING_MAX_EM);
        let title_size = heading_title_size_pt(layout);
        // `left` is the edge that lines start from, also in text that runs from the right.
        let chapter_jc = match layout.chapter_heading_style {
            ChapterHeadingStyle::Left => "left",
            ChapterHeadingStyle::Centered | ChapterHeadingStyle::Ornamental => "center",
        };
        let chapter_look = RunLook {
            fonts: title_fonts.clone(),
            bold: layout.chapter_heading_style == ChapterHeadingStyle::Left,
            case: layout.chapter_title_case,
            color: heading_color.clone(),
            tracking_em: tracking(title_tracking),
            size_pt: Some(title_size),
            ..RunLook::default()
        };
        let divider_look = RunLook {
            fonts: title_fonts.clone(),
            color: heading_color.clone(),
            tracking_em: tracking(0.06),
            size_pt: Some(divider_title_size_pt(1)),
            ..RunLook::default()
        };
        let (top, after) = chapter_space(layout);
        let title_p_pr = |before: u32, after: u32, jc: &str| {
            format!(
                "<w:keepNext/><w:keepLines/><w:suppressAutoHyphens/>\
                 <w:spacing w:before=\"{before}\" w:after=\"{after}\"/>\
                 <w:ind w:firstLine=\"0\"/><w:jc w:val=\"{jc}\"/><w:outlineLvl w:val=\"0\"/>"
            )
        };

        let mut titles = String::new();
        for (id, is_divider) in [
            ("QuireBook", true),
            ("QuireVolume", true),
            ("QuirePart", true),
            ("QuireFrontMatter", false),
            ("QuireChapter", false),
            ("QuireBackMatter", false),
            (FRONT_MATTER_DIVIDER, true),
            (CHAPTER_DIVIDER, true),
            (BACK_MATTER_DIVIDER, true),
        ] {
            Style {
                id,
                name: id,
                based_on: "Normal",
                p_pr: if is_divider {
                    title_p_pr(0, 0, "center")
                } else {
                    title_p_pr(top, after, chapter_jc)
                },
                look: if is_divider {
                    divider_look.clone()
                } else {
                    chapter_look.clone()
                },
            }
            .write(&mut titles);
        }
        // An import reads `left` and `right` as the sides of the page, so text that runs from the
        // right names neither here. Its last line starts from the right all the same.
        let subheading_jc = if edition.page.is_rtl { "both" } else { "left" };
        // Outline levels count from 0, so this one is below every title. Word's contents would
        // list the headings inside a chapter with the chapters otherwise. 9 is that of plain text.
        let below_titles = edition.deepest_title.max(6);
        for (level, deeper) in [(2, 0), (3, 0), (4, 0), (5, 1), (6, 2)] {
            let id = format!("QuireHeading{level}");
            let outline_level = (below_titles + deeper).min(9);
            Style {
                id: &id,
                name: &id,
                based_on: "Normal",
                p_pr: format!(
                    "<w:keepNext/><w:keepLines/><w:suppressAutoHyphens/>\
                     <w:spacing w:before=\"{}\" w:after=\"{}\"/><w:ind w:firstLine=\"0\"/>\
                     <w:jc w:val=\"{subheading_jc}\"/><w:outlineLvl w:val=\"{outline_level}\"/>",
                    twips(5.0),
                    twips(2.5)
                ),
                look: RunLook {
                    bold: true,
                    ..RunLook::sized(if level == 2 { 11.5 } else { 10.5 })
                },
            }
            .write(&mut titles);
        }

        let mut generated = String::new();
        Style {
            id: BASE,
            name: BASE,
            based_on: "Normal",
            p_pr: "<w:suppressAutoHyphens/>\
                   <w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>\
                   <w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>"
                .to_string(),
            look: RunLook::default(),
        }
        .write(&mut generated);
        let label_look = RunLook {
            fonts: title_fonts.clone(),
            case: match layout.chapter_title_case {
                TextCase::SmallCaps => TextCase::SmallCaps,
                TextCase::AsWritten | TextCase::Uppercase => TextCase::Uppercase,
            },
            color: heading_color.clone(),
            tracking_em: tracking((title_tracking + 0.12).min(CHAPTER_TITLE_TRACKING_MAX_EM)),
            size_pt: Some((title_size * 0.52).clamp(8.0, 11.0)),
            ..RunLook::default()
        };
        let contents_look = RunLook {
            fonts: title_fonts,
            color: heading_color,
            tracking_em: tracking(0.04),
            size_pt: Some(15.0),
            ..RunLook::default()
        };
        let italic = |size_pt: f64, tracking_em: f64| RunLook {
            italic: true,
            tracking_em,
            ..RunLook::sized(size_pt)
        };
        let head_size = layout
            .running_head_size_pt
            .clamp(RUNNING_HEAD_SIZE_MIN_PT, RUNNING_HEAD_SIZE_MAX_PT);
        let rule_color = accent(layout, layout.accent_targets.rules);
        let rule_p_pr = format!(
            "<w:keepNext/><w:pBdr><w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"{}\"/></w:pBdr>\
             <w:spacing {COLLAPSED_LINE}/>",
            rule_color.as_deref().unwrap_or("auto")
        );
        let collapsed = format!("<w:spacing {COLLAPSED_LINE}/>");
        let label_p_pr = format!("<w:keepNext/><w:keepLines/><w:jc w:val=\"{chapter_jc}\"/>");
        let untitled_p_pr = format!(
            "<w:keepNext/><w:keepLines/><w:spacing w:before=\"{top}\" w:after=\"{after}\"/>\
             <w:jc w:val=\"{chapter_jc}\"/>"
        );
        for (id, p_pr, look) in [
            (TITLE, "", RunLook::sized(20.0)),
            (SUBTITLE, "", RunLook::sized(12.0)),
            (AUTHOR, "", italic(11.0, 0.0)),
            (
                TOC,
                &*format!("<w:keepNext/><w:spacing w:after=\"{}\"/>", twips(8.0)),
                contents_look,
            ),
            (ADDED, "", RunLook::default()),
            (END, "", italic(16.0, 0.04)),
            (END_SUBTITLE, "", RunLook::sized(11.0)),
            (LABEL, &label_p_pr, label_look),
            (UNTITLED_CHAPTER, &untitled_p_pr, chapter_look),
            (
                UNTITLED_DIVIDER,
                "<w:keepNext/><w:keepLines/>",
                divider_look,
            ),
            (RULE, &rule_p_pr, RunLook::sized(1.0)),
            (ART, "<w:keepNext/>", RunLook::default()),
            (HEADER, "<w:jc w:val=\"left\"/>", RunLook::sized(head_size)),
            (FOLIO, "", RunLook::sized(FOLIO_SIZE_PT)),
            (PAGE_BREAK, &collapsed, RunLook::sized(1.0)),
        ] {
            Style {
                id,
                name: id,
                based_on: BASE,
                p_pr: p_pr.to_string(),
                look,
            }
            .write(&mut generated);
        }
        if let Some(contents) = &edition.contents {
            contents_entry_styles(&mut generated, contents, &edition.page);
        }
        Self { titles, generated }
    }
}

/// The styles of the contents entries. Word sets them on the entries it writes when it updates the
/// contents, and finds them by the names of its own `toc` styles.
fn contents_entry_styles(out: &mut String, contents: &super::Contents, page: &PageSetup) {
    let leader = match contents.style {
        TocStyle::Classic | TocStyle::Compact => " w:leader=\"dot\"",
        TocStyle::Clean => "",
    };
    let compact = contents.style == TocStyle::Compact;
    for level in 1..=contents.levels {
        // Print has three levels, and the deepest one holds every chapter below it.
        let indent = u32::from(level.min(3) - 1) * if compact { 160 } else { 240 };
        Style {
            id: &contents_entry_style(level),
            name: &format!("toc {level}"),
            based_on: BASE,
            p_pr: format!(
                "<w:tabs><w:tab w:val=\"right\"{leader} w:pos=\"{}\"/></w:tabs>\
                 <w:spacing w:after=\"{}\"/><w:ind w:left=\"{indent}\" w:firstLine=\"0\"/>\
                 <w:jc w:val=\"left\"/>",
                page.line_length(),
                if compact { 40 } else { 80 },
            ),
            look: RunLook {
                bold: level == 1 && contents.bold_outer_level,
                size_pt: compact.then_some(8.8),
                ..RunLook::default()
            },
        }
        .write(out);
    }
}

pub(super) fn contents_entry_style(level: u8) -> String {
    format!("{TOC}{level}")
}
