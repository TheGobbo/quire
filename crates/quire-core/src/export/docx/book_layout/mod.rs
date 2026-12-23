//! The opt-in book layout of a `.docx`: the manuscript as the book prints it, with title,
//! contents, added, divider and end pages, running heads and page numbers.
//!
//! The titles and text of the manuscript keep the styles they have in the clean file, so an import
//! reads the same book from either. Everything else is in paragraphs whose style ID starts with
//! `GENERATED_STYLE_PREFIX`, which an import leaves out.
//!
//! Word lays the pages out again with its own line breaks, so the page numbers are fields and only
//! the order of the pages and their left and right sides follow print.

mod margins;
mod opener;
mod pages;
mod styles;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

pub(super) use margins::MarginPart;
use margins::{MarginParts, Margins, Section, SectionStart, facing_pages_differ, set_margin_lines};
pub(super) use styles::BookStyles;
use styles::{Generated, UNTITLED_CHAPTER, chapter_space};

use super::{
    BlockFlow, BodyFrame, DocxBuildCtx, MM_TO_TWIPS, PageSetup, build_settings_xml,
    structural_style_id,
};
use crate::error::SessionError;
use crate::export::{
    ExportBlock, ExportManuscriptArgs, ExportNode, ExportScope, inlines_plain_text,
    resolve_export_blocks_with_source, resolve_target_volume,
};
use crate::model::{
    AddedPageKind, AddedPagePosition, AddedPageStart, Block, Caption, ChapterNumbers, ChapterStart,
    LayoutSpec, NodeId, PhysicalBook, TocStyle, has_visible_text, image_source_caption,
};
use crate::typeset::{effective_chapter_break_space_mm, volume_zero_heading_tracking};

/// Deepest level the contents list, for the chapters of a tree with more than two levels of
/// containers. The headings inside a chapter start below it.
const MAX_CONTENTS_LEVELS: u8 = 6;

fn twips(mm: f64) -> u32 {
    (mm * MM_TO_TWIPS).round().max(0.0) as u32
}

/// A node whose title the file prints, `depth` containers down.
struct Titled<'n, 'a> {
    node: &'n ExportNode<'a>,
    depth: usize,
}

/// One stretch of the book, in reading order.
enum Unit<'n, 'a> {
    TitlePage,
    Contents,
    /// A page of `LayoutSpec::added_pages`, by its index.
    Added(usize),
    /// A container on a page of its own.
    Divider {
        containers: Vec<Titled<'n, 'a>>,
        title: Titled<'n, 'a>,
    },
    /// The text a container holds itself, which follows its divider.
    Introduction(Titled<'n, 'a>),
    /// A chapter. `containers` open with it: print has no page for them, but the file is the
    /// manuscript too and keeps their titles.
    Chapter {
        containers: Vec<Titled<'n, 'a>>,
        title: Titled<'n, 'a>,
        /// The innermost container that a running head names.
        part: Option<&'n ExportNode<'a>>,
    },
    EndPage,
}

struct Contents {
    title: String,
    style: TocStyle,
    levels: u8,
    bold_outer_level: bool,
}

/// The book that the pages around the manuscript speak of.
struct Edition<'e> {
    book: Cow<'e, PhysicalBook>,
    lang: Option<&'e str>,
    /// The author line of the running heads, where the book has one.
    author: Option<String>,
    titles: HashMap<NodeId, String>,
    numbers: ChapterNumbers,
    zero_tracking: bool,
    page: PageSetup,
    contents: Option<Contents>,
}

impl Edition<'_> {
    /// The title print shows, which names an untitled node by its kind and number.
    fn printed_title<'t>(&'t self, node: &ExportNode<'t>) -> &'t str {
        self.titles
            .get(&node.node_id)
            .map_or(node.title, String::as_str)
    }

    fn verso_head(&self) -> &str {
        self.author.as_deref().unwrap_or(&self.book.title)
    }
}

/// Lists the units of a book in the order of `typeset::markup`.
struct Planner<'n, 'a> {
    layout: &'a LayoutSpec,
    /// Containers that opened in an earlier volume. They get no second divider.
    continued: BTreeSet<NodeId>,
    units: Vec<Unit<'n, 'a>>,
    /// Containers that wait for the next unit with a title.
    waiting: Vec<Titled<'n, 'a>>,
}

impl<'n, 'a> Planner<'n, 'a> {
    fn add_pages_at(&mut self, position: &AddedPagePosition) {
        let pages = self.layout.added_pages.iter().enumerate();
        self.units.extend(
            pages
                .filter(|(_, page)| page.enabled && page.position == *position)
                .map(|(idx, _)| Unit::Added(idx)),
        );
    }

    fn add_nodes(&mut self, nodes: &'n [ExportNode<'a>], path: &mut Vec<&'n ExportNode<'a>>) {
        for node in nodes {
            let depth = path.len();
            let title = Titled { node, depth };
            if node.children.is_empty() {
                self.add_chapter(title, path);
                continue;
            }
            if depth < 2 && !self.continued.contains(&node.node_id) {
                let containers = std::mem::take(&mut self.waiting);
                self.units.push(Unit::Divider { containers, title });
                self.add_pages_at(&AddedPagePosition::AfterDivider {
                    node_id: node.node_id,
                });
                if !node.blocks.is_empty() {
                    self.units.push(Unit::Introduction(Titled { node, depth }));
                }
            } else if node.blocks.is_empty() {
                self.waiting.push(title);
            } else {
                self.add_chapter(title, path);
            }
            path.push(node);
            self.add_nodes(&node.children, path);
            path.pop();
        }
    }

    fn add_chapter(&mut self, title: Titled<'n, 'a>, path: &[&'n ExportNode<'a>]) {
        self.units.push(Unit::Chapter {
            containers: std::mem::take(&mut self.waiting),
            title,
            part: path.iter().take(2).next_back().copied(),
        });
    }
}

impl<'a> DocxBuildCtx<'a> {
    /// Writes the body as a book and returns what the other parts take from it. `title` is the
    /// title of the file.
    pub(super) fn emit_book(
        &mut self,
        nodes: &[ExportNode<'a>],
        title: &str,
        args: &ExportManuscriptArgs,
        page: PageSetup,
    ) -> Result<BodyFrame, SessionError> {
        let layout = self.layout;
        let is_whole_work = args.scope == ExportScope::Work;
        let volume_id = args.volume_id.filter(|_| !is_whole_work);
        let volume = resolve_target_volume(self.project, volume_id)?;
        // A file that joins several volumes is one book, with the settings of the first.
        let book = if is_whole_work && self.project.volumes.len() > 1 {
            Cow::Owned(PhysicalBook {
                title: title.to_string(),
                subtitle: None,
                ..volume.clone()
            })
        } else {
            Cow::Borrowed(volume)
        };

        let mut planner = Planner {
            layout,
            continued: if is_whole_work {
                BTreeSet::new()
            } else {
                self.project.containers_continued_in(volume.id)
            },
            units: Vec::new(),
            waiting: Vec::new(),
        };
        planner.add_pages_at(&AddedPagePosition::BeforeTitle);
        if layout.include_title_page {
            planner.units.push(Unit::TitlePage);
        }
        planner.add_pages_at(&AddedPagePosition::AfterTitle);
        planner.add_pages_at(&AddedPagePosition::BeforeContents);
        if book.toc.enabled {
            planner.units.push(Unit::Contents);
        }
        planner.add_pages_at(&AddedPagePosition::AfterContents);
        planner.add_nodes(nodes, &mut Vec::new());
        planner.add_pages_at(&AddedPagePosition::BeforeEnd);
        if layout.include_end_page {
            planner.units.push(Unit::EndPage);
        }
        let units = planner.units;

        let numbers = self.project.chapter_numbers();
        let edition = {
            let lang = self.work.language_for(layout);
            let mut page = page;
            set_margin_lines(&mut page, layout);
            Edition {
                lang,
                author: book
                    .author_line
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| self.work.metadata.authors.first().cloned()),
                titles: self.work.resolved_titles_for(layout, &numbers),
                numbers,
                zero_tracking: volume_zero_heading_tracking(self.work, &book),
                page,
                contents: book.toc.enabled.then(|| Contents {
                    title: book.toc.effective_title(lang).to_string(),
                    style: book.toc.style,
                    levels: contents_levels(book.toc.depth, &units),
                    bold_outer_level: book.toc.depth >= 2 && super::has_containers(nodes),
                }),
                book,
            }
        };

        let mut parts = MarginParts::default();
        // The section being written, and where it starts in the body.
        let mut open: Option<(Section, usize)> = None;
        for (idx, unit) in units.iter().enumerate() {
            let after_text = idx
                .checked_sub(1)
                .is_some_and(|i| matches!(units[i], Unit::Introduction(_) | Unit::Chapter { .. }));
            let section = self.section_of(unit, after_text, &edition);
            let flows = section.start == SectionStart::SamePage;
            let stays = flows
                && open
                    .as_ref()
                    .is_some_and(|(current, _)| current.margins == section.margins);
            if !stays {
                if let Some((ended, from)) = open.take() {
                    let props = parts.section_props(self, &ended, &edition)?;
                    self.end_section(from, &edition.page.sect_pr_xml(&props))?;
                }
                open = Some((section, self.body_xml.len()));
            }
            self.emit_unit(unit, flows, &units, &edition)?;
        }
        let last_sect_pr_xml = match open {
            Some((last, _)) => {
                let props = parts.section_props(self, &last, &edition)?;
                edition.page.sect_pr_xml(&props)
            }
            None => edition.page.sect_pr_xml(&Default::default()),
        };

        let mut settings = String::new();
        if layout.hyphenate {
            settings.push_str("<w:autoHyphenation/>\n");
        }
        if facing_pages_differ(layout) {
            settings.push_str("<w:evenAndOddHeaders/>\n");
        }
        if edition.contents.is_some() {
            settings.push_str("<w:updateFields w:val=\"true\"/>\n");
        }
        Ok(BodyFrame {
            margin_parts: parts.into_parts(),
            styles: Some(BookStyles::new(layout, &edition)),
            settings_xml: build_settings_xml(&settings),
            last_sect_pr_xml,
        })
    }

    /// The section `unit` prints in. `after_text` tells whether a chapter or an introduction comes
    /// right before it, which a chapter that starts on the same page follows.
    fn section_of(&self, unit: &Unit<'_, 'a>, after_text: bool, edition: &Edition<'_>) -> Section {
        let start_of_text = match self.layout.chapter_start {
            ChapterStart::Recto => SectionStart::Recto,
            ChapterStart::NextPage => SectionStart::NextPage,
            ChapterStart::SamePage if after_text => SectionStart::SamePage,
            ChapterStart::SamePage => SectionStart::Recto,
        };
        let (start, margins, vertical_align) = match unit {
            Unit::TitlePage | Unit::Divider { .. } | Unit::EndPage => {
                (SectionStart::Recto, Margins::Blank, "")
            }
            Unit::Contents => (SectionStart::Recto, Margins::Contents, ""),
            Unit::Added(idx) => {
                let page = &self.layout.added_pages[*idx];
                let start = match page.starts_on {
                    AddedPageStart::Recto => SectionStart::Recto,
                    AddedPageStart::NextPage => SectionStart::NextPage,
                };
                let align = if page.kind == AddedPageKind::Credits {
                    "<w:vAlign w:val=\"bottom\"/>"
                } else {
                    ""
                };
                (start, Margins::Blank, align)
            }
            Unit::Introduction(_) => (start_of_text, Margins::Introduction, ""),
            Unit::Chapter { title, part, .. } => {
                let title_style = if title.node.title.trim().is_empty() {
                    UNTITLED_CHAPTER
                } else {
                    structural_style_id(title.node)
                };
                let part = part.map(|node| edition.printed_title(node).to_string());
                (start_of_text, Margins::Chapters { part, title_style }, "")
            }
        };
        Section {
            start,
            margins,
            vertical_align,
        }
    }

    fn emit_unit(
        &mut self,
        unit: &Unit<'_, 'a>,
        flows: bool,
        units: &[Unit<'_, 'a>],
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        match unit {
            Unit::TitlePage => self.emit_title_page(edition),
            Unit::Contents => match &edition.contents {
                Some(contents) => self.emit_contents(contents, units, edition),
                None => Ok(()),
            },
            Unit::Added(idx) => self.emit_added_page(*idx, edition),
            Unit::Divider { containers, title } => self.emit_divider(containers, title, edition),
            Unit::Introduction(title) => self.emit_text(title),
            Unit::Chapter {
                containers, title, ..
            } => {
                let space_above = if flows {
                    twips(effective_chapter_break_space_mm(self.layout))
                } else {
                    chapter_space(self.layout).0
                };
                self.emit_chapter_opening(containers, title, space_above, edition)?;
                self.emit_text(title)
            }
            Unit::EndPage => self.emit_end_page(edition),
        }
    }

    /// The blocks of a node.
    fn emit_text(&mut self, title: &Titled<'_, 'a>) -> Result<(), SessionError> {
        let node = title.node;
        let resolved = resolve_export_blocks_with_source(
            node.node_id,
            node.blocks,
            &self.project.image_overrides,
            self.include_hidden_images,
            &mut self.hidden_images_omitted,
        );
        let kept = self.layout.keep_with_next_blocks.get(&node.node_id);
        // Print starts these paragraphs flush: the first one, and any after a heading or a scene
        // break.
        let mut opens_text = true;
        for (source, block) in &resolved {
            let has_caption_below = matches!(node.blocks[source.start], Block::Image { .. })
                && source.len() == 1
                && matches!(
                    image_source_caption(node.blocks, source.start),
                    Some(Caption::Paired(_))
                );
            let flow = BlockFlow {
                keep_next: has_caption_below
                    || kept.is_some_and(|kept| kept.range(source.clone()).next().is_some()),
                no_indent: opens_text,
            };
            self.emit_block(block, title.depth + 1, false, flow)?;
            opens_text = match block {
                ExportBlock::Heading { .. } | ExportBlock::SceneBreak => true,
                ExportBlock::Paragraph { content, .. }
                    if !has_visible_text(&inlines_plain_text(content)) =>
                {
                    opens_text
                }
                _ => false,
            };
        }
        Ok(())
    }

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

/// How deep the contents go. Print counts every chapter as level 3 at most, so contents of full
/// depth reach the deepest one here.
fn contents_levels(depth: u8, units: &[Unit<'_, '_>]) -> u8 {
    let depth = depth.clamp(1, 3);
    if depth < 3 {
        return depth;
    }
    let deepest = units
        .iter()
        .filter_map(|unit| match unit {
            Unit::Chapter { title, .. } => Some(title.depth + 1),
            _ => None,
        })
        .max()
        .unwrap_or(1);
    (deepest as u8).clamp(3, MAX_CONTENTS_LEVELS)
}
