//! The sections of a book layout, with the running heads and page numbers in their margins.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::super::{DocxBuildCtx, PageSetup, SectionProps, escape_xml_text, push_xml_text};
use super::styles::{self, COLLAPSED_LINE, RunLook, accent, text_runs};
use super::{Edition, twips};
use crate::error::SessionError;
use crate::model::bounds::{
    BOUNDS, PAGE_NUMBER_SIZE_MAX_PT, RUNNING_HEAD_SIZE_MAX_PT, RUNNING_HEAD_SIZE_MIN_PT,
    RUNNING_HEAD_TRACKING_MAX_EM, RUNNING_HEAD_TRACKING_MIN_EM,
};
use crate::model::{LayoutSpec, MM_TO_PT, PageDirection, PageNumberPosition, RunningHeadRecto};
use crate::typeset::markup::marginal_clearance_mm;

const REL_TYPE_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const REL_TYPE_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
const MAIN_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::export::docx) enum MarginKind {
    Header,
    Footer,
}

impl MarginKind {
    pub(in crate::export::docx) fn content_type(self) -> &'static str {
        match self {
            Self::Header => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"
            }
            Self::Footer => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"
            }
        }
    }

    pub(in crate::export::docx) fn relationship_type(self) -> &'static str {
        match self {
            Self::Header => REL_TYPE_HEADER,
            Self::Footer => REL_TYPE_FOOTER,
        }
    }
}

/// One `word/header*.xml` or `word/footer*.xml`.
pub(in crate::export::docx) struct MarginPart {
    pub(in crate::export::docx) kind: MarginKind,
    pub(in crate::export::docx) rel_id: String,
    pub(in crate::export::docx) filename: String,
    pub(in crate::export::docx) xml: String,
}

/// The page a section starts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SectionStart {
    Recto,
    NextPage,
    /// The page the section before it ends on.
    SamePage,
}

/// What the margins of a section hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Margins {
    /// Title, added, divider and end pages, and full-page plates.
    Blank,
    /// Contents pages have a page number and no running head.
    Contents,
    /// The text that a container opens with. Its recto head can only name the book.
    Introduction,
    /// The recto head reads the chapter title from the paragraphs in `title_style`.
    Chapters {
        part: Option<String>,
        title_style: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Section {
    pub(super) start: SectionStart,
    pub(super) margins: Margins,
    /// `w:vAlign`, for a page of words that do not start at its top.
    pub(super) vertical_align: &'static str,
    /// Whether its first page opens a chapter or an introduction, which sets that page apart.
    pub(super) opens_text: bool,
    /// Whether a picture reaches the edges of its pages.
    pub(super) bleeds: bool,
    /// Suppresses printed folios on pages before the numbering anchor while keeping running heads.
    pub(super) suppress_folio: bool,
    /// Restarts printed page numbering at this section (`<w:pgNumType w:start="N"/>`).
    pub(super) page_num_start: Option<u16>,
    /// True when physical rectos carry even printed page numbers in Word (e.g. starting at 240 on
    /// a physical recto), so Word's `even` header/footer and mirrored margins land on the recto.
    pub(super) invert_page_parity: bool,
    /// True when the preceding section already used inverted printed parity, so a recto section
    /// break must target an even printed number (`<w:type w:val="evenPage"/>`).
    pub(super) recto_break_is_even: bool,
}

/// A side of the page as it lies open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy)]
enum FolioPlace {
    Center,
    Side(Side),
    /// The outer edge of a page that can be a recto or a verso.
    OuterOfEither,
}

/// Whether left and right pages differ in their margins.
pub(super) fn facing_pages_differ(layout: &LayoutSpec) -> bool {
    layout.running_headers
        || matches!(
            layout.page_number_position,
            PageNumberPosition::BottomOuter | PageNumberPosition::TopOuter
        )
}

/// Places the running head and the page number where print has them: the head on its line and the
/// foot of the page number each keep their distance to the edge of the paper.
pub(super) fn set_margin_lines(page: &mut PageSetup, layout: &LayoutSpec) {
    let (head_mm, foot_mm) = marginal_clearance_mm(layout);
    let line_mm = 1.25 * RUNNING_HEAD_SIZE_MAX_PT.max(PAGE_NUMBER_SIZE_MAX_PT) / MM_TO_PT;
    // A header or footer that reaches the text moves the text.
    let within = |clearance_mm: f64, margin: u32| {
        twips(clearance_mm).min(margin.saturating_sub(twips(line_mm)))
    };
    page.header = within(head_mm, page.top);
    page.footer = within(foot_mm, page.bottom);
}

/// Writes each distinct header and footer once.
#[derive(Default)]
pub(super) struct MarginParts {
    parts: Vec<MarginPart>,
    by_content: HashMap<(MarginKind, String), usize>,
    /// How many parts there are of each kind, which numbers their files.
    counts: HashMap<MarginKind, usize>,
}

impl MarginParts {
    pub(super) fn into_parts(self) -> Vec<MarginPart> {
        self.parts
    }

    fn rel_id(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        kind: MarginKind,
        paragraphs: String,
    ) -> Result<String, SessionError> {
        let key = (kind, paragraphs);
        if let Some(&idx) = self.by_content.get(&key) {
            return Ok(self.parts[idx].rel_id.clone());
        }
        let (root, stem) = match kind {
            MarginKind::Header => ("hdr", "header"),
            MarginKind::Footer => ("ftr", "footer"),
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <w:{root} xmlns:w=\"{MAIN_NS}\">{}</w:{root}>\n",
            key.1
        );
        ctx.charge_bytes(xml.len())?;
        let rel_id = ctx.alloc_rel_id();
        let number = self.counts.entry(kind).or_default();
        *number += 1;
        self.by_content.insert(key, self.parts.len());
        self.parts.push(MarginPart {
            kind,
            rel_id: rel_id.clone(),
            filename: format!("{stem}{number}.xml"),
            xml,
        });
        Ok(rel_id)
    }

    /// What `section` sets, with the headers and footers of its pages.
    pub(super) fn section_props(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        section: &Section,
        edition: &Edition<'_>,
    ) -> Result<SectionProps, SessionError> {
        let effective_position = if section.suppress_folio {
            PageNumberPosition::None
        } else {
            ctx.layout.page_number_position
        };
        let lines = MarginLines {
            layout: ctx.layout,
            effective_position,
            is_rtl: ctx.is_rtl,
            right_bound: edition.page.binding.side == PageDirection::Rtl,
            invert_page_parity: section.invert_page_parity,
            edition,
        };
        // A chapter opens without its running head. With nothing at the top of any page the first
        // one is like the others.
        let has_top_line =
            ctx.layout.running_headers || effective_position == PageNumberPosition::TopOuter;
        let opens_page = has_top_line && section.opens_text;
        // Word picks `default` for odd printed page numbers and `even` for even printed page
        // numbers. When physical rectos carry even printed numbers, swap the two templates so
        // outer edges and alternating running heads stay pinned to physical recto/verso.
        let default_is_recto = !section.invert_page_parity;
        let mut pages = vec![("default", lines.of_page(&section.margins, default_is_recto))];
        if facing_pages_differ(ctx.layout) {
            pages.push(("even", lines.of_page(&section.margins, !default_is_recto)));
        }
        if opens_page {
            pages.push(("first", lines.of_opening_page(section.start)));
        }
        let mut headers = String::new();
        let mut footers = String::new();
        for (page, (header, footer)) in pages {
            let id = self.rel_id(ctx, MarginKind::Header, header)?;
            let _ = write!(
                headers,
                "<w:headerReference w:type=\"{page}\" r:id=\"{id}\"/>"
            );
            let id = self.rel_id(ctx, MarginKind::Footer, footer)?;
            let _ = write!(
                footers,
                "<w:footerReference w:type=\"{page}\" r:id=\"{id}\"/>"
            );
        }
        Ok(SectionProps {
            margin_refs: headers + &footers,
            start: match section.start {
                SectionStart::Recto if section.recto_break_is_even => {
                    "<w:type w:val=\"evenPage\"/>"
                }
                SectionStart::Recto => "<w:type w:val=\"oddPage\"/>",
                SectionStart::NextPage => "<w:type w:val=\"nextPage\"/>",
                SectionStart::SamePage => "<w:type w:val=\"continuous\"/>",
            },
            page_num_start: section.page_num_start,
            vertical_align: section.vertical_align,
            title_page: if opens_page { "<w:titlePg/>" } else { "" },
        })
    }
}

/// Writes the lines of the top and bottom margins.
struct MarginLines<'e> {
    layout: &'e LayoutSpec,
    effective_position: PageNumberPosition,
    is_rtl: bool,
    right_bound: bool,
    invert_page_parity: bool,
    edition: &'e Edition<'e>,
}

impl MarginLines<'_> {
    /// The edge away from the spine.
    fn outer(&self, is_recto: bool) -> Side {
        if is_recto != self.right_bound {
            Side::Right
        } else {
            Side::Left
        }
    }

    /// The header and the footer of a page inside a section.
    fn of_page(&self, margins: &Margins, is_recto: bool) -> (String, String) {
        let position = self.effective_position;
        let outer = self.outer(is_recto);
        let folio_foot = match position {
            PageNumberPosition::None | PageNumberPosition::TopOuter => blank(),
            PageNumberPosition::BottomCenter => self.folio(FolioPlace::Center),
            PageNumberPosition::BottomOuter => self.folio(FolioPlace::Side(outer)),
        };
        let head = match margins {
            Margins::Blank => return (blank(), blank()),
            Margins::Contents => {
                return match position {
                    PageNumberPosition::None => (blank(), blank()),
                    PageNumberPosition::TopOuter => (blank(), self.folio(FolioPlace::Center)),
                    PageNumberPosition::BottomCenter | PageNumberPosition::BottomOuter => {
                        (blank(), folio_foot)
                    }
                };
            }
            Margins::Introduction if self.layout.running_head_recto != RunningHeadRecto::Book => {
                None
            }
            Margins::Introduction | Margins::Chapters { .. } => self
                .layout
                .running_headers
                .then(|| self.head_runs(margins, is_recto)),
        };
        let folio_beside_head = position == PageNumberPosition::TopOuter;
        let header = match head {
            Some(head) => self.head_line(&head, outer, folio_beside_head),
            None if folio_beside_head => self.folio(FolioPlace::Side(outer)),
            None => blank(),
        };
        (header, folio_foot)
    }

    /// The header and the footer of the page a chapter opens on, which has no running head. A page
    /// number that belongs beside the head goes to the foot.
    fn of_opening_page(&self, start: SectionStart) -> (String, String) {
        let place = match self.effective_position {
            PageNumberPosition::None => return (blank(), blank()),
            PageNumberPosition::BottomCenter | PageNumberPosition::TopOuter => FolioPlace::Center,
            PageNumberPosition::BottomOuter if start == SectionStart::Recto => {
                FolioPlace::Side(self.outer(true))
            }
            PageNumberPosition::BottomOuter => FolioPlace::OuterOfEither,
        };
        (blank(), self.folio(place))
    }

    /// The author on a verso. On a recto the chapter, its part and chapter, or the book.
    fn head_runs(&self, margins: &Margins, is_recto: bool) -> String {
        let l = self.layout;
        let r_pr = RunLook {
            italic: l.running_head_italic,
            case: l.running_head_case,
            color: accent(l, l.accent_targets.running_head),
            tracking_em: if self.edition.zero_tracking {
                0.0
            } else {
                l.running_head_tracking_em
                    .clamp(RUNNING_HEAD_TRACKING_MIN_EM, RUNNING_HEAD_TRACKING_MAX_EM)
            },
            size_pt: Some(
                l.running_head_size_pt
                    .clamp(RUNNING_HEAD_SIZE_MIN_PT, RUNNING_HEAD_SIZE_MAX_PT),
            ),
            rtl: self.is_rtl,
            ..RunLook::default()
        }
        .xml();
        let book_title = &self.edition.book.title;
        if !is_recto {
            return text_runs(self.edition.verso_head(), &r_pr);
        }
        let Margins::Chapters { part, title_style } = margins else {
            return text_runs(book_title, &r_pr);
        };
        // A reader that does not know the field shows its last result, here the book title.
        let chapter = field_runs(&format!("STYLEREF \"{title_style}\""), book_title, &r_pr);
        match (l.running_head_recto, part) {
            (RunningHeadRecto::Book, _) => text_runs(book_title, &r_pr),
            (RunningHeadRecto::PartAndChapter, Some(part)) => {
                text_runs(&format!("{part} \u{b7} "), &r_pr) + &chapter
            }
            (RunningHeadRecto::PartAndChapter, None) | (RunningHeadRecto::Chapter, _) => chapter,
        }
    }

    fn page_number(&self) -> String {
        let look = RunLook {
            size_pt: Some(
                BOUNDS
                    .layout
                    .page_number_size_pt
                    .clamp(self.layout.page_number_size_pt),
            ),
            rtl: self.is_rtl,
            ..RunLook::default()
        };
        field_runs("PAGE", "1", &look.xml())
    }

    /// The running head at the outer edge, or at the inner one with the page number outside it.
    fn head_line(&self, head: &str, outer: Side, folio_beside_head: bool) -> String {
        if !folio_beside_head {
            return self.line(styles::HEADER, "", "", self.jc(outer), head);
        }
        let folio = self.page_number();
        // A line of text that runs from the right starts there, and so do its tab stops.
        let starts_with_folio = outer == if self.is_rtl { Side::Right } else { Side::Left };
        let (first, last) = if starts_with_folio {
            (folio.as_str(), head)
        } else {
            (head, folio.as_str())
        };
        let tabs = format!(
            "<w:tabs><w:tab w:val=\"right\" w:pos=\"{}\"/></w:tabs>",
            self.edition.page.text_width()
        );
        let runs = format!("{first}<w:r><w:tab/></w:r>{last}");
        self.line(styles::HEADER, "", &tabs, "left", &runs)
    }

    fn folio(&self, place: FolioPlace) -> String {
        let folio = self.page_number();
        match place {
            FolioPlace::Center => self.line(styles::FOLIO, "", "", "center", &folio),
            FolioPlace::Side(side) => self.line(styles::FOLIO, "", "", self.jc(side), &folio),
            FolioPlace::OuterOfEither => {
                // The only placement that follows the page: `outside` is the right of an odd
                // printed page, flipping when physical rectos carry even printed page numbers.
                let edge = if self.right_bound != self.invert_page_parity {
                    "inside"
                } else {
                    "outside"
                };
                let frame = format!(
                    "<w:framePr w:wrap=\"around\" w:vAnchor=\"text\" w:hAnchor=\"margin\" \
                     w:xAlign=\"{edge}\" w:y=\"1\"/>"
                );
                // The frame stands beside the paragraph after it, which gives the footer its
                // height.
                self.line(styles::FOLIO, &frame, "", "left", &folio)
                    + &self.line(styles::FOLIO, "", "", "left", "")
            }
        }
    }

    /// `w:jc` counts `left` as the edge that a paragraph starts from.
    fn jc(&self, side: Side) -> &'static str {
        if (side == Side::Left) != self.is_rtl {
            "left"
        } else {
            "right"
        }
    }

    fn line(&self, style: &str, frame: &str, tabs: &str, jc: &str, runs: &str) -> String {
        let bidi = if self.is_rtl { "<w:bidi/>" } else { "" };
        format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{frame}{tabs}{bidi}<w:jc w:val=\"{jc}\"/>\
             </w:pPr>{runs}</w:p>"
        )
    }
}

fn blank() -> String {
    format!(
        "<w:p><w:pPr><w:pStyle w:val=\"{}\"/><w:spacing {COLLAPSED_LINE}/></w:pPr></w:p>",
        styles::FOLIO
    )
}

/// A field Word computes, with the text to show until it does.
pub(super) fn field_runs(instruction: &str, result: &str, r_pr: &str) -> String {
    let mut out = field_start_runs(instruction, r_pr);
    let _ = write!(out, "<w:r>{r_pr}<w:t xml:space=\"preserve\">");
    push_xml_text(&mut out, result);
    let _ = write!(
        out,
        "</w:t></w:r><w:r>{r_pr}<w:fldChar w:fldCharType=\"end\"/></w:r>"
    );
    out
}

/// A field up to its result.
pub(super) fn field_start_runs(instruction: &str, r_pr: &str) -> String {
    format!(
        "<w:r>{r_pr}<w:fldChar w:fldCharType=\"begin\"/></w:r>\
         <w:r>{r_pr}<w:instrText xml:space=\"preserve\"> {} </w:instrText></w:r>\
         <w:r>{r_pr}<w:fldChar w:fldCharType=\"separate\"/></w:r>",
        escape_xml_text(instruction)
    )
}
