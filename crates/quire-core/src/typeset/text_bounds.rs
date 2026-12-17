//! Check shaped text against physical trim, chapter headings against printed folios, and the
//! text of an added page against its text area.

use std::collections::HashMap;
use std::ops::Range;

use typst::foundations::Value;
use typst::introspection::{Location, Tag};
use typst::layout::{Abs, Frame, FrameItem, Point, Rect, Transform};
use typst::pdf::{ArtifactElem, ArtifactKind};
use typst::text::TextItem;
use typst_layout::PagedDocument;

use crate::diagnostics::{StructuredWarning, truncate_snippet, visit_markers};
use crate::model::{AddedPage, LayoutSpec};

/// `layout` is the one the document was typeset with: its margins bound the text area, and its
/// added pages name the pages that markers place.
pub(super) fn check_text_bounds(
    document: &PagedDocument,
    layout: &LayoutSpec,
    window: Range<usize>,
    page_base: usize,
    out: &mut Vec<StructuredWarning>,
) {
    let added = added_pages_by_index(document, layout);
    // Only the top and bottom margin lines count: too much text grows up or down, while its
    // lines wrap between the side margins.
    let area = (
        Abs::mm(layout.margin_top_mm),
        Abs::mm(layout.trim_height_mm - layout.margin_bottom_mm),
    );
    // A heading can start before a preview window and finish inside it. Follow
    // the tags from the start of the slice, but check only the rendered pages.
    let mut heading = None;
    for (idx, page) in document.pages().iter().take(window.end).enumerate() {
        let added_page = added.get(&idx).copied();
        let mut ink = PageInk {
            heading,
            trim: page.frame.size().to_point(),
            area: added_page.map(|_| area),
            ..Default::default()
        };
        ink.walk(&page.frame, Transform::identity(), idx >= window.start);
        heading = ink.heading;
        let page_number = page_base.saturating_add(idx + 1);
        if let Some(text) = ink.outside {
            out.push(StructuredWarning::text_outside_trim(
                page_number,
                truncate_snippet(text, 48),
            ));
        } else if let (Some(text), Some(added_page)) = (ink.past_area, added_page) {
            out.push(StructuredWarning::added_page_text_overflow(
                page_number,
                added_page.id.clone(),
                added_page.kind,
                truncate_snippet(text, 48),
            ));
        }
        if let Some(text) = ink.overlap {
            out.push(StructuredWarning::chapter_folio_overlap(
                page_number,
                truncate_snippet(text, 48),
            ));
        }
    }
}

/// The added page each marked page shows, by page index in `document`. An added page sets its
/// text in one unbreakable block, so the text never continues on another page.
fn added_pages_by_index<'a>(
    document: &PagedDocument,
    layout: &'a LayoutSpec,
) -> HashMap<usize, &'a AddedPage> {
    let mut pages = HashMap::new();
    if layout.added_pages.is_empty() {
        return pages;
    }
    visit_markers(document, |kind, dict, pos| {
        if kind != Some("added-page") {
            return;
        }
        if let Ok(Value::Str(id)) = dict.get("added_id")
            && let Some(page) = layout.added_pages.iter().find(|p| p.id == id.as_str())
        {
            pages.insert(pos.page.get() - 1, page);
        }
    });
    pages
}

/// Recheck the margin candidate on a page with known trim loss. Another line
/// on the same page can still need independent advice about the text block.
pub(crate) fn run_crosses_trim(run: &TextItem, local: Transform, trim: Point) -> bool {
    let mut ink = PageInk {
        trim,
        ..Default::default()
    };
    ink.observe(run, local);
    ink.outside.is_some()
}

#[derive(Default)]
struct PageInk<'a> {
    trim: Point,
    /// The top and bottom of the text area, on an added page only.
    area: Option<(Abs, Abs)>,
    heading: Option<Location>,
    marginal: Option<(Location, ArtifactKind)>,
    title_ink: Vec<(Rect, &'a str)>,
    outside: Option<&'a str>,
    past_area: Option<&'a str>,
    overlap: Option<&'a str>,
}

impl<'a> PageInk<'a> {
    fn walk(&mut self, frame: &'a Frame, transform: Transform, rendered: bool) {
        for (pos, item) in frame.items() {
            let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
            match item {
                FrameItem::Group(group) => {
                    self.walk(&group.frame, local.pre_concat(group.transform), rendered)
                }
                FrameItem::Tag(Tag::Start(elem, ..)) => {
                    if elem.label().is_some_and(|label| {
                        matches!(
                            label.resolve().as_str(),
                            "quire-chapter-heading" | "quire-chapter-heading-flow"
                        )
                    }) {
                        self.heading = elem.location();
                    } else if let Some(kind @ (ArtifactKind::Header | ArtifactKind::Footer)) = elem
                        .to_packed::<ArtifactElem>()
                        .and_then(|a| *a.kind.as_option())
                    {
                        self.marginal = elem.location().map(|loc| (loc, kind));
                    }
                }
                FrameItem::Tag(Tag::End(loc, ..)) => {
                    if self.heading == Some(*loc) {
                        self.heading = None;
                    }
                    if self.marginal.is_some_and(|(start, _)| start == *loc) {
                        self.marginal = None;
                    }
                }
                FrameItem::Text(run) if rendered => self.observe(run, local),
                _ => {}
            }
        }
    }

    fn observe(&mut self, run: &'a TextItem, local: Transform) {
        let heading = self.heading.is_some() && self.marginal.is_none();
        // Typst emits the footer after the body. Quire only prints a folio there.
        let footer =
            matches!(self.marginal, Some((_, ArtifactKind::Footer))) && !self.title_ink.is_empty();
        if run.text.trim().is_empty() || (self.outside.is_some() && !heading && !footer) {
            return;
        }

        let face = run.font.ttf();
        let unit = run.size / run.font.units_per_em();
        let linear = Transform {
            tx: Abs::zero(),
            ty: Abs::zero(),
            ..local
        };
        // If the face's full bounding box fits at this origin, the glyph fits.
        // Only inspect individual outlines near the trim or for folio collisions.
        let bounds = ink_bounds(face.global_bounding_box(), unit, linear);
        let mut pen = Point::zero();
        for glyph in &run.glyphs {
            let offset = Point::new(glyph.x_offset.at(run.size), -glyph.y_offset.at(run.size));
            let pos = (pen + offset).transform(local);
            pen += Point::new(glyph.x_advance.at(run.size), -glyph.y_advance.at(run.size));
            if !heading && !footer && !self.spills(bounds, pos) && !self.leaves_area(bounds, pos) {
                continue;
            }
            let Some(raw) = face.glyph_bounding_box(ttf_parser::GlyphId(glyph.id)) else {
                continue;
            };
            if raw.x_min >= raw.x_max || raw.y_min >= raw.y_max {
                continue;
            }
            let ink = ink_bounds(raw, unit, linear);
            if self.outside.is_none() && self.spills(ink, pos) {
                self.outside = Some(&run.text);
            }
            if self.past_area.is_none() && self.leaves_area(ink, pos) {
                self.past_area = Some(&run.text);
            }
            let rect = Rect::new(ink.min + pos, ink.max + pos);
            if heading {
                self.title_ink.push((rect, &run.text));
            } else if footer
                && self.overlap.is_none()
                && let Some((_, text)) = self.title_ink.iter().find(|(title, _)| {
                    title.min.x < rect.max.x
                        && rect.min.x < title.max.x
                        && title.min.y < rect.max.y
                        && rect.min.y < title.max.y
                })
            {
                self.overlap = Some(text);
            }
        }
    }

    fn spills(&self, bounds: Rect, pos: Point) -> bool {
        let min = pos + bounds.min;
        let max = pos + bounds.max;
        min.x < Abs::zero() || min.y < Abs::zero() || max.x > self.trim.x || max.y > self.trim.y
    }

    fn leaves_area(&self, bounds: Rect, pos: Point) -> bool {
        self.area.is_some_and(|(top, bottom)| {
            pos.y + bounds.min.y < top || pos.y + bounds.max.y > bottom
        })
    }
}

// Font outlines and offsets use y-up coordinates. Page coordinates increase downwards.
fn ink_bounds(b: ttf_parser::Rect, unit: Abs, linear: Transform) -> Rect {
    let point =
        |x: i16, y: i16| Point::new(unit * f64::from(x), -unit * f64::from(y)).transform(linear);
    let top_left = point(b.x_min, b.y_max);
    let bottom_right = point(b.x_max, b.y_min);
    if linear.is_identity() {
        return Rect::new(top_left, bottom_right);
    }
    let top_right = point(b.x_max, b.y_max);
    let bottom_left = point(b.x_min, b.y_min);
    Rect::new(
        top_left.min(bottom_right).min(top_right).min(bottom_left),
        top_left.max(bottom_right).max(top_right).max(bottom_left),
    )
}
