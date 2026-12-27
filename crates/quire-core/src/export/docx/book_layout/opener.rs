//! What opens a chapter or a divider page: titles with the label, ornament and rule around them.

use std::fmt::Write as _;

use super::super::{DocxBuildCtx, ExportNode, PageSetup, push_xml_text, structural_style_id};
use super::artwork::{Art, Ornament};
use super::styles::{self, COLLAPSED_LINE, Generated, RunLook, Space, chapter_space};
use super::{Edition, Titled, twips};
use crate::error::SessionError;
use crate::images::ImageRole;
use crate::model::bounds::BOUNDS;
use crate::model::{
    ChapterHeadingOrnamentPosition, LayoutSpec, NodeId, NodeKind, PageOrnamentSpec,
};
use crate::typeset::markup::{
    chapter_label, divider_title_size_pt, heading_gap_mm, heading_prints_rule,
};

/// Length of the rule under a chapter title, and of the one on a title or divider page.
const HEADING_RULE_MM: f64 = 28.0;
pub(super) const PAGE_RULE_MM: f64 = 34.0;
/// Where the words of a page of their own start, as a share of the height the art above and
/// below them leaves. Print centers most of these pages, and only Word can: others ignore
/// `w:vAlign`.
const PAGE_WORDS_TOP: f64 = 0.28;

/// One line of a stack, from top to bottom.
pub(super) enum StackPart<'n, 'a> {
    Art(Art),
    Label(String),
    /// The title of a container.
    Container(&'n Titled<'n, 'a>),
    /// The title of a chapter, in the style that `chapter_space` is set in.
    Chapter(&'n Titled<'n, 'a>),
    Words {
        style: &'static str,
        text: String,
        /// More space above than the gap of the stack.
        extra_before: u32,
    },
    Rule {
        length_mm: f64,
    },
}

/// Space above, between and below the parts of a stack, in twips.
#[derive(Clone, Copy)]
pub(super) struct StackSpace {
    pub(super) top: u32,
    pub(super) gap: u32,
    pub(super) bottom: u32,
}

/// Puts the art of `ornament` where it prints around `words`. Art behind the words goes above
/// them, as faint as it prints, because each word processor places floating art its own way.
pub(super) fn with_ornament<'n, 'a>(
    words: Vec<StackPart<'n, 'a>>,
    ornament: Option<Ornament>,
) -> Vec<StackPart<'n, 'a>> {
    let Some(ornament) = ornament else {
        return words;
    };
    let art = StackPart::Art(ornament.art);
    let mut stack = words;
    match ornament.position {
        ChapterHeadingOrnamentPosition::Below => stack.push(art),
        ChapterHeadingOrnamentPosition::Above | ChapterHeadingOrnamentPosition::Behind => {
            stack.insert(0, art);
        }
    }
    stack
}

pub(super) fn page_gap(spec: &PageOrnamentSpec) -> u32 {
    twips(BOUNDS.page_ornament.gap_mm.clamp(spec.gap_mm))
}

/// The style of a title on a page of its own. A container whose chapters are all in another volume
/// is a chapter in this file, so its style brings it back as one.
fn divider_style_id(node: &ExportNode<'_>) -> &'static str {
    match node.kind {
        _ if !node.children.is_empty() => structural_style_id(node),
        NodeKind::FrontMatter => styles::FRONT_MATTER_DIVIDER,
        NodeKind::BackMatter => styles::BACK_MATTER_DIVIDER,
        _ => styles::CHAPTER_DIVIDER,
    }
}

/// The bookmark a contents entry finds the title of `id` by.
pub(super) fn title_bookmark(id: NodeId) -> String {
    format!("_Toc{:08}", id.0)
}

impl<'a> DocxBuildCtx<'a> {
    /// The page of a container: its title, under those of `containers` that get no page here.
    pub(super) fn emit_divider(
        &mut self,
        containers: &[Titled<'_, 'a>],
        divider: &Titled<'_, 'a>,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let layout: &'a LayoutSpec = self.layout;
        let spec = &layout.divider_ornament;
        let words: Vec<_> = containers
            .iter()
            .chain([divider])
            .map(StackPart::Container)
            .collect();
        let id = divider.node.node_id;
        let art = match layout.divider_page_assets.get(&id) {
            Some(asset) => {
                let height_mm = self.body_h_mm * 0.7;
                self.layout_art(ImageRole::DividerPage, asset, Some(id), height_mm)?
            }
            None => None,
        };
        let stack = if let Some(art) = art {
            // The page prints this art alone. The title stays under it, because the file is the
            // manuscript too.
            let mut stack = vec![StackPart::Art(art)];
            stack.extend(words);
            stack
        } else {
            let ornament = self.ornament(spec.ornament(ImageRole::DividerOrnament))?;
            let mut stack = with_ornament(words, ornament);
            if spec.show_rule {
                stack.push(StackPart::Rule {
                    length_mm: PAGE_RULE_MM,
                });
            }
            stack
        };
        let space = StackSpace {
            top: self.page_top(&stack, &edition.page),
            gap: page_gap(spec),
            bottom: 0,
        };
        self.emit_stack(&stack, space, before_num_start, edition)
    }

    /// The space over `stack` on a page of its own.
    pub(super) fn page_top(&self, stack: &[StackPart<'_, 'a>], page: &PageSetup) -> u32 {
        let art: f64 = stack
            .iter()
            .map(|part| match part {
                StackPart::Art(art) => art.height_mm,
                _ => 0.0,
            })
            .sum();
        let room = page.text_depth().saturating_sub(twips(art));
        (f64::from(room) * PAGE_WORDS_TOP).round() as u32
    }

    /// The opening of a chapter. `space_above` is in twips.
    pub(super) fn emit_chapter_opening(
        &mut self,
        containers: &[Titled<'_, 'a>],
        chapter: &Titled<'_, 'a>,
        space_above: u32,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let layout: &'a LayoutSpec = self.layout;
        let label = edition.numbers.get(chapter.node.node_id).and_then(|n| {
            chapter_label(layout, edition.lang, n, edition.printed_title(chapter.node))
        });
        let mut words: Vec<_> = containers.iter().map(StackPart::Container).collect();
        words.extend(label.map(StackPart::Label));
        words.push(if chapter.node.children.is_empty() {
            StackPart::Chapter(chapter)
        } else {
            StackPart::Container(chapter)
        });
        let ornament = self.ornament(layout.heading_ornament())?;
        let rule = heading_prints_rule(layout, ornament.as_ref().map(|o| o.position));
        let mut stack = with_ornament(words, ornament);
        if rule {
            stack.push(StackPart::Rule {
                length_mm: HEADING_RULE_MM,
            });
        }
        let space = StackSpace {
            top: space_above,
            gap: twips(heading_gap_mm(layout)),
            bottom: chapter_space(layout).1,
        };
        self.emit_stack(&stack, space, before_num_start, edition)
    }

    pub(super) fn emit_stack(
        &mut self,
        stack: &[StackPart<'_, 'a>],
        space: StackSpace,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        for (i, part) in stack.iter().enumerate() {
            let before = if i == 0 { space.top } else { 0 };
            let after = if i + 1 == stack.len() {
                space.bottom
            } else {
                space.gap
            };
            let own = Space {
                before: Some(before),
                after: Some(after),
            };
            match part {
                StackPart::Art(art) => self.emit_art(*art, own)?,
                StackPart::Label(text) => self.emit_generated(
                    &Generated {
                        style: styles::LABEL,
                        space: own,
                        ..Generated::default()
                    },
                    text,
                )?,
                StackPart::Container(title) => {
                    let look = if title.depth == 0 {
                        RunLook::default()
                    } else {
                        RunLook::sized(divider_title_size_pt(title.depth + 1))
                    };
                    let styles = (divider_style_id(title.node), styles::UNTITLED_DIVIDER);
                    self.emit_title(title, styles, own, &look, before_num_start, edition)?;
                }
                StackPart::Chapter(title) => {
                    // A space the style already sets stays there, where one edit moves every
                    // chapter.
                    let (style_before, style_after) = chapter_space(self.layout);
                    let own = Space {
                        before: Some(before).filter(|b| *b != style_before),
                        after: Some(after).filter(|a| *a != style_after),
                    };
                    let look = RunLook::default();
                    let styles = (structural_style_id(title.node), styles::UNTITLED_CHAPTER);
                    self.emit_title(title, styles, own, &look, before_num_start, edition)?;
                }
                StackPart::Words {
                    style,
                    text,
                    extra_before,
                } => self.emit_generated(
                    &Generated {
                        style,
                        space: Space {
                            before: Some(before + extra_before),
                            after: Some(after),
                        },
                        ..Generated::default()
                    },
                    text,
                )?,
                StackPart::Rule { length_mm } => {
                    let side = edition.page.line_length().saturating_sub(twips(*length_mm)) / 2;
                    self.emit_generated(
                        &Generated {
                            style: styles::RULE,
                            space: own,
                            indent: Some((side, side)),
                            ..Generated::default()
                        },
                        "",
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The title paragraph of a node, which brings the node back on import. A node without a title
    /// keeps an empty one and prints its fallback title in the second style.
    fn emit_title(
        &mut self,
        title: &Titled<'_, 'a>,
        (style, untitled_style): (&'static str, &'static str),
        space: Space,
        look: &RunLook,
        before_num_start: bool,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let node = title.node;
        let is_untitled = node.title.trim().is_empty();
        let outline_level = title.depth.min(8);
        let tc = edition
            .contents
            .as_ref()
            .filter(|c| c.split_tc && title.level() <= c.levels)
            .map(|_| {
                let table = if before_num_start { 'P' } else { 'C' };
                super::pages::tc_field_runs(edition.printed_title(node), title.level(), Some(table))
            })
            .unwrap_or_default();
        let before = self.body_xml.len();
        let _ = write!(self.body_xml, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>");
        if self.is_rtl {
            self.body_xml.push_str("<w:bidi/>");
        }
        if is_untitled {
            let _ = write!(
                self.body_xml,
                "<w:spacing w:before=\"0\" w:after=\"0\" {COLLAPSED_LINE}/>"
            );
        } else {
            self.body_xml.push_str(&space.xml());
        }
        let _ = write!(
            self.body_xml,
            "<w:outlineLvl w:val=\"{outline_level}\"/></w:pPr>"
        );
        let runs = if is_untitled {
            title_runs(node.title, &RunLook::sized(1.0).xml())
        } else {
            self.bookmarked(edition, node.node_id, &title_runs(node.title, &look.xml()))
        };
        self.body_xml.push_str(&runs);
        self.body_xml.push_str("</w:p>\n");
        self.check_xml_growth(before)?;
        if !is_untitled {
            if !tc.is_empty() {
                // Keep the `TC` field in a collapsed `QuireGenerated*` paragraph glued to the
                // heading so re-importing the DOCX never counts it as an omitted writer field.
                self.emit_generated_runs(
                    &Generated {
                        style: styles::PAGE_BREAK,
                        keep_next: true,
                        ..Generated::default()
                    },
                    &tc,
                )?;
            }
            return Ok(());
        }
        let look = RunLook {
            rtl: self.is_rtl,
            ..look.clone()
        };
        let runs = title_runs(edition.printed_title(node), &look.xml());
        let runs = self.bookmarked(edition, node.node_id, &runs) + &tc;
        self.emit_generated_runs(
            &Generated {
                style: untitled_style,
                space,
                outline_level: Some(outline_level),
                ..Generated::default()
            },
            &runs,
        )
    }

    fn bookmarked(&mut self, edition: &Edition<'_>, id: NodeId, runs: &str) -> String {
        if edition.contents.is_none() {
            return runs.to_string();
        }
        self.bookmark(&title_bookmark(id), runs)
    }

    pub(super) fn bookmark(&mut self, name: &str, runs: &str) -> String {
        let id = self.alloc_docpr_id();
        format!(
            "<w:bookmarkStart w:id=\"{id}\" w:name=\"{name}\"/>{runs}<w:bookmarkEnd w:id=\"{id}\"/>"
        )
    }
}

fn title_runs(title: &str, r_pr: &str) -> String {
    let mut out = format!("<w:r>{r_pr}<w:t xml:space=\"preserve\">");
    push_xml_text(&mut out, title);
    out.push_str("</w:t></w:r>");
    out
}
