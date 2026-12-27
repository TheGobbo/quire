//! The opt-in book layout of a `.docx`: the manuscript as the book prints it, with title,
//! contents, added, divider and end pages, running heads and page numbers.
//!
//! The titles and text of the manuscript keep the styles they have in the clean file, so an import
//! reads the same book from either. Everything else is in paragraphs of the styles that
//! `style_names` lists as generated, which an import leaves out.
//!
//! Word lays the pages out again with its own line breaks, so the page numbers are fields and only
//! the order of the pages and their left and right sides follow print.

mod artwork;
mod margins;
mod opener;
mod pages;
mod sections;
mod styles;
#[cfg(test)]
mod tests;
mod text;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

pub(super) use margins::MarginPart;
use margins::{Margins, Section, SectionStart, facing_pages_differ, set_margin_lines};
use sections::{BodySections, PageEnd};
pub(super) use styles::BookStyles;
use styles::{CONTENTS_ENTRIES, UNTITLED_CHAPTER, chapter_space};

use super::{
    BodyFrame, DocxBuildCtx, MM_TO_TWIPS, PageSetup, build_settings_xml, structural_style_id,
};
use crate::error::SessionError;
use crate::export::{
    ExportBlock, ExportManuscriptArgs, ExportNode, ExportScope, resolve_export_blocks_with_source,
    resolve_target_volume,
};
use crate::model::bounds::{PAGE_NUMBER_FIRST_MAX, PAGE_NUMBER_FIRST_MIN};
use crate::model::{
    AddedPageKind, AddedPagePosition, AddedPageStart, ChapterNumbers, ChapterStart, LayoutSpec,
    LiteraryNode, NodeId, PageNumberPosition, PhysicalBook, TocStyle, Work,
};
use crate::structure::volume_openings;
use crate::typeset::markup::{ResolvedPageNumberAnchor, resolve_page_number_anchor};
use crate::typeset::{effective_chapter_break_space_mm, volume_zero_heading_tracking};

/// The deepest level that Word counts titles to and has contents styles for. Titles below it
/// belong to it.
const MAX_CONTENTS_LEVELS: usize = CONTENTS_ENTRIES.len();

fn twips(mm: f64) -> u32 {
    (mm * MM_TO_TWIPS).round().max(0.0) as u32
}

/// The blocks of a node, each with its place in the source of the node.
type NodeText<'a> = Vec<(Range<usize>, ExportBlock<'a>)>;

/// A node whose title and text the file prints, `depth` containers down.
struct Titled<'n, 'a> {
    node: &'n ExportNode<'a>,
    text: &'n [(Range<usize>, ExportBlock<'a>)],
    depth: usize,
}

impl Titled<'_, '_> {
    /// The level of the title, `1` for an outermost node.
    fn level(&self) -> u8 {
        (self.depth + 1).min(MAX_CONTENTS_LEVELS) as u8
    }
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
    /// When numbering starts at a later chapter and earlier entries appear in the Contents, emit
    /// two `TOC \f` fields (`P` with `\n` for pre-anchor entries, `C` for numbered entries) so
    /// Word never regenerates page numbers on unnumbered pre-anchor entries.
    split_tc: bool,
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
    /// The level of the deepest title. The headings inside a chapter are below it.
    deepest_title: u8,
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
    texts: &'n HashMap<NodeId, NodeText<'a>>,
    /// The nodes that a divider opens.
    dividers: HashSet<NodeId>,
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

    fn titled(&self, node: &'n ExportNode<'a>, depth: usize) -> Titled<'n, 'a> {
        let text = self.texts.get(&node.node_id).map_or(&[][..], Vec::as_slice);
        Titled { node, text, depth }
    }

    fn add_nodes(&mut self, nodes: &'n [ExportNode<'a>], path: &mut Vec<&'n ExportNode<'a>>) {
        for node in nodes {
            let title = self.titled(node, path.len());
            if self.dividers.contains(&node.node_id) {
                let containers = std::mem::take(&mut self.waiting);
                self.units.push(Unit::Divider { containers, title });
                self.add_pages_at(&AddedPagePosition::AfterDivider {
                    node_id: node.node_id,
                });
                if !node.blocks.is_empty() {
                    let introduction = self.titled(node, path.len());
                    self.units.push(Unit::Introduction(introduction));
                }
            } else if holds_text(node) {
                self.add_chapter(title, path);
            } else {
                self.waiting.push(title);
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

/// Whether a node is one of those that a volume prints one after the other. Others only hold them.
fn holds_text(node: &ExportNode<'_>) -> bool {
    !node.blocks.is_empty() || node.children.is_empty()
}

/// How the book opens the nodes of this file.
struct Openings {
    dividers: HashSet<NodeId>,
    /// Whether the contents have titles of containers to set apart.
    has_containers: bool,
}

impl Openings {
    /// `nodes` are the part of the tree that this file holds. What opens them depends on the whole
    /// tree, because a container stays one when all of its chapters are in another volume.
    fn new(work: &Work, nodes: &[ExportNode<'_>], continued: &BTreeSet<NodeId>) -> Self {
        fn collect<'w>(
            nodes: &[ExportNode<'_>],
            tree: &HashMap<NodeId, &'w LiteraryNode>,
            out: &mut Vec<&'w LiteraryNode>,
        ) {
            for node in nodes {
                if holds_text(node) {
                    out.extend(tree.get(&node.node_id));
                }
                collect(&node.children, tree, out);
            }
        }
        let mut in_volume = Vec::new();
        collect(nodes, &work.node_map(), &mut in_volume);
        let ancestors = work.ancestor_containers_map();
        let has_containers = in_volume.iter().any(|node| {
            !node.children.is_empty() || ancestors.get(&node.id).is_some_and(|a| !a.is_empty())
        });
        Self {
            dividers: volume_openings(&in_volume, &ancestors, continued).divider_ids(),
            has_containers,
        }
    }
}

impl<'a> DocxBuildCtx<'a> {
    /// The text of every node in `nodes`. Puts its pictures in the file, before any that the layout
    /// adds.
    fn resolve_texts(
        &mut self,
        nodes: &[ExportNode<'a>],
        texts: &mut HashMap<NodeId, NodeText<'a>>,
    ) -> Result<(), SessionError> {
        for node in nodes {
            let text = resolve_export_blocks_with_source(
                node.node_id,
                node.blocks,
                &self.project.image_overrides,
                self.include_hidden_images,
                &mut self.hidden_images_omitted,
            );
            for (_, block) in &text {
                self.register_images(block)?;
            }
            texts.insert(node.node_id, text);
            self.resolve_texts(&node.children, texts)?;
        }
        Ok(())
    }

    fn register_images(&mut self, block: &ExportBlock<'a>) -> Result<(), SessionError> {
        match block {
            ExportBlock::Image { asset_id, .. } => {
                self.register_image(asset_id)?;
            }
            ExportBlock::BlockQuote(inner) => {
                for block in inner {
                    self.register_images(block)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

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

        let mut texts = HashMap::new();
        self.resolve_texts(nodes, &mut texts)?;
        let manuscript_media = self.media.len();
        let continued = if is_whole_work {
            BTreeSet::new()
        } else {
            self.project.containers_continued_in(volume.id)
        };
        let openings = Openings::new(self.work, nodes, &continued);
        let mut planner = Planner {
            layout,
            texts: &texts,
            dividers: openings.dividers,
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
        let deepest_title = deepest_title_level(&units);
        let anchor = if layout.page_number_position == PageNumberPosition::None {
            ResolvedPageNumberAnchor::FirstPage
        } else {
            resolve_page_number_anchor(
                layout.page_number_start,
                units.iter().filter_map(|unit| match unit {
                    Unit::Introduction(t) | Unit::Chapter { title: t, .. } => {
                        Some((t.node.node_id, t.node.kind))
                    }
                    _ => None,
                }),
            )
        };

        let numbers = self.project.chapter_numbers();
        let edition = {
            let lang = self.work.language_for(layout);
            let mut page = page;
            set_margin_lines(&mut page, layout);
            let toc_levels = contents_levels(book.toc.depth, deepest_title);
            let split_tc = book.toc.enabled
                && layout.page_number_position != PageNumberPosition::None
                && has_pre_anchor_contents_entries(&units, layout, toc_levels, anchor);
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
                    levels: toc_levels,
                    bold_outer_level: book.toc.depth >= 2 && openings.has_containers,
                    split_tc,
                }),
                deepest_title,
                book,
            }
        };

        let first_folio = layout
            .page_number_first
            .clamp(PAGE_NUMBER_FIRST_MIN as u16, PAGE_NUMBER_FIRST_MAX as u16);
        let mut before_num_start = matches!(anchor, ResolvedPageNumberAnchor::AtNode(_));
        let mut pending_first_page_num = (layout.page_number_position != PageNumberPosition::None
            && anchor == ResolvedPageNumberAnchor::FirstPage
            && first_folio != 1)
            .then_some(first_folio);
        let mut parity_inverted = false;

        let mut sections = BodySections::default();
        let mut page_end = PageEnd::Page;
        for (unit_idx, unit) in units.iter().enumerate() {
            let is_num_start_unit = is_anchor_unit(unit, anchor);
            if is_num_start_unit {
                before_num_start = false;
            }
            let page_num_start = if is_num_start_unit {
                Some(first_folio)
            } else {
                pending_first_page_num.take()
            };
            let mut section = self.section_of(
                unit,
                page_end,
                &edition,
                before_num_start,
                page_num_start,
                is_num_start_unit,
            );
            let starts_even = page_num_start.is_some_and(|n| n.is_multiple_of(2));
            if starts_even && section.start == SectionStart::Recto {
                // Never emit `<w:type w:val="oddPage"/>` alongside an even `<w:pgNumType w:start/>`,
                // which conflicts in Word's page-parity engine.
                section.start = SectionStart::NextPage;
            }
            if parity_inverted {
                section.invert_page_parity = true;
                section.recto_break_is_even = true;
            } else if starts_even && unit_idx == 0 {
                // Physical page 1 is always recto. Starting it on an even folio inverts Word's
                // odd/even header and mirror-margin parity for this section and subsequent ones.
                section.invert_page_parity = true;
                section.recto_break_is_even = false;
                parity_inverted = true;
            }
            let flows = section.start == SectionStart::SamePage;
            sections.begin(self, section, &edition)?;
            self.emit_unit(
                unit,
                flows,
                before_num_start,
                anchor,
                &units,
                &mut sections,
                &edition,
            )?;
            page_end = match unit {
                Unit::Introduction(_) | Unit::Chapter { .. } => sections.end_of_text(),
                _ => PageEnd::Page,
            };
        }
        let (last_sect_pr_xml, margin_parts) = sections.finish(self, &edition)?;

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
        let parity_warning = (layout.page_number_position != PageNumberPosition::None
            && (first_folio.is_multiple_of(2)
                || (matches!(anchor, ResolvedPageNumberAnchor::AtNode(_))
                    && layout.chapter_start != ChapterStart::Recto)))
            .then_some(first_folio);
        Ok(BodyFrame {
            manuscript_media,
            margin_parts,
            styles: Some(BookStyles::new(layout, &edition)),
            settings_xml: build_settings_xml(&settings),
            last_sect_pr_xml,
            parity_warning,
        })
    }

    /// The section `unit` prints in. `page_end` is what comes right before it: a chapter that
    /// starts on the same page goes under text, and on a new page after a plate or when page
    /// numbering begins at this chapter.
    fn section_of(
        &self,
        unit: &Unit<'_, 'a>,
        page_end: PageEnd,
        edition: &Edition<'_>,
        suppress_folio: bool,
        page_num_start: Option<u16>,
        is_num_start_unit: bool,
    ) -> Section {
        let mut start_of_text = match (self.layout.chapter_start, page_end) {
            (ChapterStart::SamePage, PageEnd::Text) => SectionStart::SamePage,
            (ChapterStart::SamePage, PageEnd::Plate) | (ChapterStart::NextPage, _) => {
                SectionStart::NextPage
            }
            (ChapterStart::SamePage, PageEnd::Page) | (ChapterStart::Recto, _) => {
                SectionStart::Recto
            }
        };
        if is_num_start_unit && start_of_text == SectionStart::SamePage {
            start_of_text = SectionStart::NextPage;
        }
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
            // One that continues a page does not open it.
            opens_text: matches!(unit, Unit::Introduction(_) | Unit::Chapter { .. })
                && start != SectionStart::SamePage,
            start,
            margins,
            vertical_align,
            bleeds: false,
            suppress_folio,
            page_num_start,
            invert_page_parity: false,
            recto_break_is_even: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_unit(
        &mut self,
        unit: &Unit<'_, 'a>,
        flows: bool,
        before_num_start: bool,
        anchor: ResolvedPageNumberAnchor,
        units: &[Unit<'_, 'a>],
        sections: &mut BodySections,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        match unit {
            Unit::TitlePage => self.emit_title_page(edition),
            Unit::Contents => match &edition.contents {
                Some(contents) => self.emit_contents(contents, units, anchor, edition),
                None => Ok(()),
            },
            Unit::Added(idx) => self.emit_added_page(*idx, before_num_start, edition),
            Unit::Divider { containers, title } => {
                self.emit_divider(containers, title, before_num_start, edition)
            }
            Unit::Introduction(title) => self.emit_text(title, sections, edition),
            Unit::Chapter {
                containers, title, ..
            } => {
                let space_above = if flows {
                    twips(effective_chapter_break_space_mm(self.layout))
                } else {
                    chapter_space(self.layout).0
                };
                self.emit_chapter_opening(
                    containers,
                    title,
                    space_above,
                    before_num_start,
                    edition,
                )?;
                self.emit_text(title, sections, edition)
            }
            Unit::EndPage => self.emit_end_page(edition),
        }
    }
}

fn is_anchor_unit(unit: &Unit<'_, '_>, anchor: ResolvedPageNumberAnchor) -> bool {
    matches!(
        unit,
        Unit::Introduction(t) | Unit::Chapter { title: t, .. }
            if anchor == ResolvedPageNumberAnchor::AtNode(t.node.node_id)
    )
}

fn has_pre_anchor_contents_entries(
    units: &[Unit<'_, '_>],
    layout: &LayoutSpec,
    contents_levels: u8,
    anchor: ResolvedPageNumberAnchor,
) -> bool {
    if !matches!(anchor, ResolvedPageNumberAnchor::AtNode(_)) {
        return false;
    }
    for unit in units {
        if is_anchor_unit(unit, anchor) {
            return false;
        }
        match unit {
            Unit::Added(idx) => {
                let page = &layout.added_pages[*idx];
                if page.list_in_contents && page.kind != AddedPageKind::BlankLeaf {
                    return true;
                }
            }
            Unit::Divider { containers, title }
            | Unit::Chapter {
                containers, title, ..
            } if containers
                .iter()
                .chain([title])
                .any(|t| t.level() <= contents_levels) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn deepest_title_level(units: &[Unit<'_, '_>]) -> u8 {
    let levels = units.iter().filter_map(|unit| match unit {
        Unit::Divider { title, .. } | Unit::Chapter { title, .. } => Some(title.level()),
        _ => None,
    });
    levels.max().unwrap_or(1)
}

/// How deep the contents go. Print counts every chapter as level 3 at most, so contents of full
/// depth reach the deepest title here.
fn contents_levels(depth: u8, deepest_title: u8) -> u8 {
    match depth.clamp(1, 3) {
        3 => deepest_title.max(3),
        depth => depth,
    }
}
