//! The pages of a book that hold none of its manuscript: title, contents, added and end pages.

use super::super::{DocxBuildCtx, escape_xml_text};
use super::margins::field_start_runs;
use super::opener::{PAGE_RULE_MM, StackPart, StackSpace, page_gap, title_bookmark, with_ornament};
use super::styles::{self, Generated, RunLook, Space, text_runs};
use super::{Contents, Edition, Unit, twips};
use crate::error::SessionError;
use crate::images::ImageRole;
use crate::model::{AddedPage, AddedPageKind, AssetId, LayoutSpec, MM_TO_PT};
use crate::typeset::markup::body_leading_gap_pt;
use crate::typeset::{resolve_end_page_lines_for_work, resolve_title_page_lines};

const END_RULE_MM: f64 = 28.0;
/// How far an epigraph stays from the left edge of the text, as a share of its width.
const EPIGRAPH_INDENT: f64 = 0.22;

/// The space over a line of a title or end page, on top of what the body leaves between two
/// paragraphs.
fn line_gap(layout: &LayoutSpec, gap_mm: f64) -> u32 {
    twips(gap_mm + body_leading_gap_pt(layout) / MM_TO_PT)
}

fn printed(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|s| !s.is_empty())
}

impl<'a> DocxBuildCtx<'a> {
    pub(super) fn emit_title_page(&mut self, edition: &Edition<'_>) -> Result<(), SessionError> {
        let layout: &'a LayoutSpec = self.layout;
        if self.emit_page_art(ImageRole::TitlePage, layout.title_page_asset.as_ref())? {
            return Ok(());
        }
        let lines = resolve_title_page_lines(self.work, &edition.book);
        let words = |style, text: &str, extra_before| StackPart::Words {
            style,
            text: text.to_string(),
            extra_before,
        };
        let mut stack = vec![words(styles::TITLE, &lines.title, 0)];
        if let Some(subtitle) = printed(lines.subtitle.as_deref()) {
            stack.push(words(styles::SUBTITLE, subtitle, line_gap(layout, 4.0)));
        }
        let spec = &layout.title_page_ornament;
        let ornament = self.ornament(spec.ornament(ImageRole::TitlePageOrnament))?;
        let mut stack = with_ornament(stack, ornament);
        if spec.show_rule {
            stack.push(StackPart::Rule {
                length_mm: PAGE_RULE_MM,
            });
        }
        if let Some(author) = printed(lines.author.as_deref()) {
            stack.push(words(styles::AUTHOR, author, line_gap(layout, 12.0)));
        }
        self.emit_page_stack(&stack, page_gap(spec), edition)
    }

    pub(super) fn emit_end_page(&mut self, edition: &Edition<'_>) -> Result<(), SessionError> {
        let layout: &'a LayoutSpec = self.layout;
        if self.emit_page_art(ImageRole::EndPage, layout.end_page_asset.as_ref())? {
            return Ok(());
        }
        let lines = resolve_end_page_lines_for_work(self.work, &edition.book);
        let mut stack = vec![StackPart::Words {
            style: styles::END,
            text: lines.title,
            extra_before: 0,
        }];
        if let Some(subtitle) = lines.subtitle {
            stack.push(StackPart::Words {
                style: styles::END_SUBTITLE,
                text: subtitle,
                extra_before: line_gap(layout, 4.0),
            });
        }
        let spec = &layout.end_page_ornament;
        let ornament = self.ornament(spec.ornament(ImageRole::EndPageOrnament))?;
        let mut stack = with_ornament(stack, ornament);
        if spec.show_rule {
            stack.push(StackPart::Rule {
                length_mm: END_RULE_MM,
            });
        }
        self.emit_page_stack(&stack, page_gap(spec), edition)
    }

    /// The words of a title or end page set their own distances, and only an ornament or a rule
    /// takes the gap.
    fn emit_page_stack(
        &mut self,
        stack: &[StackPart<'_, 'a>],
        gap: u32,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        for (i, part) in stack.iter().enumerate() {
            let next_is_words = matches!(stack.get(i + 1), Some(StackPart::Words { .. }));
            let takes_gap = match part {
                StackPart::Art(_) => i + 1 < stack.len(),
                _ => i + 1 < stack.len() && !next_is_words,
            };
            let space = StackSpace {
                top: if i == 0 {
                    self.page_top(stack, &edition.page)
                } else {
                    0
                },
                gap: 0,
                bottom: if takes_gap { gap } else { 0 },
            };
            self.emit_stack(std::slice::from_ref(part), space, false, edition)?;
        }
        Ok(())
    }

    /// Art that takes the place of the words of a page. `false` when there is none to show, so the
    /// page falls back to its words as it does in print.
    fn emit_page_art(
        &mut self,
        role: ImageRole,
        asset: Option<&AssetId>,
    ) -> Result<bool, SessionError> {
        let Some(asset) = asset else {
            return Ok(false);
        };
        // The line that holds the art is a little taller than the art.
        let Some(art) = self.layout_art(role, asset, None, self.body_h_mm * 0.94)? else {
            return Ok(false);
        };
        self.emit_art(art, Space::default())?;
        Ok(true)
    }

    pub(super) fn emit_added_page(
        &mut self,
        idx: usize,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let page: &'a AddedPage = &self.layout.added_pages[idx];
        let marker = self.contents_marker(idx, before_num_start, edition);
        if page.kind == AddedPageKind::BlankLeaf {
            // LibreOffice drops a last page with no text at all.
            for opens_page in [false, true] {
                self.emit_generated(
                    &Generated {
                        style: styles::PAGE_BREAK,
                        opens_page,
                        ..Generated::default()
                    },
                    "\u{a0}",
                )?;
            }
            return Ok(());
        }
        if !marker.is_empty() {
            self.emit_generated_runs(
                &Generated {
                    style: styles::PAGE_BREAK,
                    ..Generated::default()
                },
                &marker,
            )?;
        }
        if self.emit_page_art(ImageRole::AddedPage, page.asset_id.as_ref())? {
            return Ok(());
        }

        let heading = printed(page.heading.as_deref());
        let text = printed(page.text.as_deref());
        let source = printed(page.source.as_deref());
        let bold = |size| RunLook {
            bold: true,
            ..RunLook::sized(size)
        };
        let italic = |size| RunLook {
            italic: true,
            ..RunLook::sized(size)
        };
        // Each line with the space under it in mm.
        let (align, lines): (_, Vec<(Option<&str>, RunLook, f64)>) = match page.kind {
            AddedPageKind::HalfTitle => {
                let title = heading
                    .or(text)
                    .or(printed(Some(&edition.book.title)))
                    .unwrap_or(&page.name);
                let look = RunLook {
                    tracking_em: 0.04,
                    ..RunLook::sized(14.0)
                };
                ("center", vec![(Some(title), look, 0.0)])
            }
            AddedPageKind::Dedication => (
                "center",
                vec![(heading, bold(10.0), 4.0), (text, italic(10.5), 0.0)],
            ),
            AddedPageKind::Epigraph => (
                self.page_side_jc(true),
                vec![
                    (text.or(heading), italic(10.0), 3.0),
                    (source, RunLook::sized(9.0), 0.0),
                ],
            ),
            AddedPageKind::Credits => (
                self.page_side_jc(false),
                vec![(heading, bold(9.0), 3.0), (text, RunLook::sized(8.5), 0.0)],
            ),
            AddedPageKind::BlankLeaf => unreachable!("handled above"),
        };
        // Credits stand at the foot of the page, which the section sees to.
        let mut top = if page.kind == AddedPageKind::Credits {
            0
        } else {
            self.page_top(&[], &edition.page)
        };
        let indent = (page.kind == AddedPageKind::Epigraph).then(|| {
            let width = f64::from(edition.page.line_length());
            let side = (width * EPIGRAPH_INDENT).round() as u32;
            if self.is_rtl { (0, side) } else { (side, 0) }
        });
        for (text, look, after_mm) in lines {
            let Some(text) = text else { continue };
            self.emit_generated(
                &Generated {
                    style: styles::ADDED,
                    space: Space {
                        before: Some(std::mem::take(&mut top)),
                        after: Some(twips(after_mm)),
                    },
                    indent,
                    align: Some(align),
                    look,
                    ..Generated::default()
                },
                text,
            )?;
        }
        Ok(())
    }

    /// `w:jc` counts `left` as the edge that lines start from, and these pages mean a side of the
    /// paper.
    fn page_side_jc(&self, is_right: bool) -> &'static str {
        if is_right == self.is_rtl {
            "left"
        } else {
            "right"
        }
    }

    /// Makes the contents list an added page, whose words are no title.
    fn contents_marker(
        &mut self,
        idx: usize,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> String {
        let page = &self.layout.added_pages[idx];
        let Some(contents) = &edition.contents else {
            return String::new();
        };
        if !is_listed(page) {
            return String::new();
        }
        let table = contents
            .split_tc
            .then_some(if before_num_start { 'P' } else { 'C' });
        let entry = tc_field_runs(&page.name, 1, table);
        self.bookmark(&page_bookmark(idx), &entry)
    }

    /// Emits one `TOC` field wrapping `entries`, closing it in a collapsed end paragraph.
    fn emit_toc_field(
        &mut self,
        instruction: &str,
        entries: &[(u8, String, String)],
        r_pr: &str,
    ) -> Result<(), SessionError> {
        let mut opening = field_start_runs(instruction, "");
        for (level, title, bookmark) in entries {
            let link = format!(
                "{}<w:hyperlink w:anchor=\"{bookmark}\" w:history=\"1\">{}</w:hyperlink>",
                std::mem::take(&mut opening),
                text_runs(title, r_pr),
            );
            self.emit_generated_runs(
                &Generated {
                    style: styles::CONTENTS_ENTRIES[usize::from(*level) - 1].0,
                    ..Generated::default()
                },
                &link,
            )?;
        }
        self.emit_generated_runs(
            &Generated {
                style: styles::PAGE_BREAK,
                ..Generated::default()
            },
            &format!("{opening}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"),
        )
    }

    /// The contents, as a field that Word fills in again when it opens the file. Until then it
    /// lists the same titles, without the page numbers that only the reader of the file can know.
    pub(super) fn emit_contents(
        &mut self,
        contents: &Contents,
        units: &[Unit<'_, 'a>],
        anchor: crate::typeset::markup::ResolvedPageNumberAnchor,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        self.emit_generated(
            &Generated {
                style: styles::CONTENTS_TITLE,
                ..Generated::default()
            },
            &contents.title,
        )?;
        let mut pre_entries: Vec<(u8, String, String)> = Vec::new();
        let mut post_entries: Vec<(u8, String, String)> = Vec::new();
        let mut lists_added_page = false;
        let mut before_num_start = matches!(
            anchor,
            crate::typeset::markup::ResolvedPageNumberAnchor::AtNode(_)
        );
        for unit in units {
            if super::is_anchor_unit(unit, anchor) {
                before_num_start = false;
            }
            let target = if contents.split_tc && before_num_start {
                &mut pre_entries
            } else {
                &mut post_entries
            };
            match unit {
                Unit::Added(idx) if is_listed(&self.layout.added_pages[*idx]) => {
                    lists_added_page = true;
                    let name = self.layout.added_pages[*idx].name.clone();
                    target.push((1, name, page_bookmark(*idx)));
                }
                Unit::Divider { containers, title }
                | Unit::Chapter {
                    containers, title, ..
                } => {
                    for title in containers.iter().chain([title]) {
                        let level = title.level();
                        if level <= contents.levels {
                            target.push((
                                level,
                                edition.printed_title(title.node).to_string(),
                                title_bookmark(title.node.node_id),
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        let r_pr = RunLook {
            rtl: self.is_rtl,
            ..RunLook::default()
        }
        .xml();
        if contents.split_tc {
            if !pre_entries.is_empty() {
                self.emit_toc_field("TOC \\f P \\h \\z \\n", &pre_entries, &r_pr)?;
            }
            if !post_entries.is_empty() {
                self.emit_toc_field("TOC \\f C \\h \\z", &post_entries, &r_pr)?;
            }
            return Ok(());
        }
        let omit_pages = self.layout.page_number_position == crate::model::PageNumberPosition::None;
        let instruction = format!(
            "TOC \\o \"1-{}\" \\h \\z \\u{}{}",
            contents.levels,
            if lists_added_page { " \\f" } else { "" },
            if omit_pages { " \\n" } else { "" },
        );
        self.emit_toc_field(&instruction, &post_entries, &r_pr)
    }
}

/// Builds a Word `TC` field marking one Contents entry at `level` (and optional table identifier).
pub(super) fn tc_field_runs(title: &str, level: u8, table: Option<char>) -> String {
    let name = title.replace('\\', "\\\\").replace('"', "\\\"");
    let table_switch = match table {
        Some(id) => format!(" \\f {id}"),
        None => String::new(),
    };
    format!(
        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r>\
         <w:r><w:instrText xml:space=\"preserve\"> TC \"{}\" \\l \"{level}\"{table_switch} </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"end\"/></w:r>",
        escape_xml_text(&name)
    )
}

fn is_listed(page: &AddedPage) -> bool {
    page.list_in_contents && page.kind != AddedPageKind::BlankLeaf
}

fn page_bookmark(idx: usize) -> String {
    format!("_TocPage{idx:08}")
}
