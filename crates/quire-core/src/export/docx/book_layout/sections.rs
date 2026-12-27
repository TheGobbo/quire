//! The sections of the body, in the order they are written.

use super::super::DocxBuildCtx;
use super::Edition;
use super::margins::{MarginPart, MarginParts, Margins, Section, SectionStart};
use super::styles::{self, Generated};
use crate::error::SessionError;

/// What the page before a unit ends with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PageEnd {
    /// A page of its own, or none.
    Page,
    Text,
    Plate,
}

/// Follows the body as it is written and gives each stretch its section.
#[derive(Default)]
pub(super) struct BodySections {
    parts: MarginParts,
    /// The section being written, and where it starts in the body.
    open: Option<(Section, usize)>,
    /// The section that goes on when text follows the plate being written.
    after_plate: Option<Section>,
}

impl BodySections {
    pub(super) fn end_of_text(&self) -> PageEnd {
        if self.after_plate.is_some() {
            PageEnd::Plate
        } else {
            PageEnd::Text
        }
    }

    /// Starts `section`, unless it flows on in the open one.
    pub(super) fn begin(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        section: Section,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        self.after_plate = None;
        let stays = section.start == SectionStart::SamePage
            && section.page_num_start.is_none()
            && (self.open.as_ref()).is_some_and(|(open, _)| {
                open.margins == section.margins
                    && open.suppress_folio == section.suppress_folio
                    && open.invert_page_parity == section.invert_page_parity
            });
        if stays {
            return Ok(());
        }
        self.end_open(ctx, edition)?;
        self.open = Some((section, ctx.body_xml.len()));
        Ok(())
    }

    /// Puts what comes next, a full-page plate, on pages of its own. A plate that nothing comes
    /// before takes the page that the section around it starts on.
    pub(super) fn begin_plate(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        bleeds: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let mut start = SectionStart::NextPage;
        let mut plate_page_num_start = None;
        let mut plate_invert_parity = self
            .open
            .as_ref()
            .is_some_and(|(s, _)| s.invert_page_parity)
            || self
                .after_plate
                .as_ref()
                .is_some_and(|s| s.invert_page_parity);
        let mut plate_recto_even = plate_invert_parity;
        if self.after_plate.is_none()
            && let Some((text, from)) = &self.open
        {
            plate_invert_parity = text.invert_page_parity;
            plate_recto_even = text.recto_break_is_even;
            self.after_plate = Some(Section {
                start: SectionStart::NextPage,
                opens_text: false,
                page_num_start: None,
                recto_break_is_even: text.invert_page_parity,
                ..text.clone()
            });
            if *from == ctx.body_xml.len() {
                start = text.start;
                plate_page_num_start = text.page_num_start;
                self.open = None;
            }
        }
        self.end_open(ctx, edition)?;
        let plate = Section {
            start,
            margins: Margins::Blank,
            vertical_align: "",
            opens_text: false,
            bleeds,
            suppress_folio: true,
            page_num_start: plate_page_num_start,
            invert_page_parity: plate_invert_parity,
            recto_break_is_even: plate_recto_even,
        };
        self.open = Some((plate, ctx.body_xml.len()));
        Ok(())
    }

    /// Goes back to the pages of the text for what the body has from `from` on, if a plate comes
    /// before it.
    pub(super) fn go_on_after_plate(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        from: usize,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let Some(text) = self.after_plate.take() else {
            return Ok(());
        };
        let written = ctx.body_xml.split_off(from);
        self.end_open(ctx, edition)?;
        self.open = Some((text, ctx.body_xml.len()));
        ctx.body_xml.push_str(&written);
        Ok(())
    }

    /// The `w:sectPr` that ends the body, and the headers and footers of all sections.
    pub(super) fn finish(
        mut self,
        ctx: &mut DocxBuildCtx<'_>,
        edition: &Edition<'_>,
    ) -> Result<(String, Vec<MarginPart>), SessionError> {
        let sect_pr = match self.open.take() {
            Some((last, _)) => self.sect_pr_xml(ctx, &last, edition)?,
            None => edition.page.sect_pr_xml(&Default::default()),
        };
        Ok((sect_pr, self.parts.into_parts()))
    }

    fn sect_pr_xml(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        section: &Section,
        edition: &Edition<'_>,
    ) -> Result<String, SessionError> {
        let props = self.parts.section_props(ctx, section, edition)?;
        Ok(if section.bleeds {
            edition.page.bleeding().sect_pr_xml(&props)
        } else if section.invert_page_parity {
            edition.page.swapped_sides().sect_pr_xml(&props)
        } else {
            edition.page.sect_pr_xml(&props)
        })
    }

    fn end_open(
        &mut self,
        ctx: &mut DocxBuildCtx<'_>,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let Some((ended, from)) = self.open.take() else {
            return Ok(());
        };
        let sect_pr = self.sect_pr_xml(ctx, &ended, edition)?;
        ctx.end_section(from, &sect_pr)
    }
}

impl DocxBuildCtx<'_> {
    /// Ends the section that starts at `from` in the body. Word reads the properties of a section
    /// from its last paragraph.
    fn end_section(&mut self, from: usize, sect_pr: &str) -> Result<(), SessionError> {
        const P_PR_END: &str = "</w:pPr>";
        let written = &self.body_xml[from..];
        let last_p_pr = written
            .trim_end()
            .ends_with("</w:p>")
            .then(|| written.rfind(P_PR_END))
            .flatten();
        let sect_pr = sect_pr.trim_end();
        match last_p_pr {
            Some(at) => {
                self.body_xml.insert_str(from + at, sect_pr);
                self.charge_bytes(sect_pr.len())
            }
            // A table, or nothing at all, has no paragraph to hold them.
            None => {
                self.emit_generated(
                    &Generated {
                        style: styles::PAGE_BREAK,
                        ..Generated::default()
                    },
                    "",
                )?;
                self.end_section(from, sect_pr)
            }
        }
    }
}
