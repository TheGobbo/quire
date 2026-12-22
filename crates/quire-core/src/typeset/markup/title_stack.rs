//! The stack a chapter heading or the words of a title, divider or end page print in: an ornament
//! above, below or behind the title, and a rule under it, with one set gap between the parts.

use std::collections::HashMap;

use super::inlines::{escape_typst_markup, escape_typst_string};
use super::{
    PreparedAsset, body_leading_gap_pt, resolve_end_page_lines_for_work, resolve_title_page_lines,
};
use crate::images::{ImageRole, body_height_mm, body_width_mm, fit_contain_f64};
use crate::model::bounds::{
    BOUNDS, CHAPTER_ORNAMENT_GAP_MAX_MM, CHAPTER_ORNAMENT_GAP_MIN_MM, CHAPTER_TITLE_SIZE_MAX_PT,
    CHAPTER_TITLE_SIZE_MIN_PT,
};
use crate::model::{
    AssetId, ChapterHeadingOrnamentPosition, ChapterHeadingStyle, ChapterStart, LayoutSpec,
    MM_TO_PT, PageOrnamentSpec, PhysicalBook, TitleOrnament, Work,
};

/// An ornament's Typst markup and the size it prints at where the page has room for it.
pub(super) struct PrintedOrnament {
    pub(super) position: ChapterHeadingOrnamentPosition,
    /// Draws the art as tall as the Typst length `height`.
    markup: String,
    height_mm: f64,
}

impl PrintedOrnament {
    /// `None` when the artwork did not load, so the title prints without it.
    pub(super) fn new(
        ornament: TitleOrnament<'_>,
        layout: &LayoutSpec,
        prepared_assets: &HashMap<AssetId, PreparedAsset>,
    ) -> Option<Self> {
        let pa = prepared_assets.get(ornament.asset)?;
        let marker = ornament.role.ornament_marker()?;
        let vpath = ornament
            .fade()
            .and_then(|opacity| pa.faded_vpath(opacity))
            .unwrap_or(&pa.vpath);
        // `prepare_virtual_assets` always populates `intrinsic_size`; synthetic dim-less assets
        // in tests fall back to a 1:1 square so every ornament stays a uniform block image.
        let (aspect_w, aspect_h) = pa.aspect_dims().unwrap_or((1.0, 1.0));
        let (width_mm, height_mm) = fit_contain_f64(
            aspect_w,
            aspect_h,
            body_width_mm(layout),
            ornament.height_mm,
        );
        // A block, not an inline image: inline, the art would sit on a text line and carry that
        // line's descender room, which would print as extra space beside the gap.
        let markup = format!(
            "#metadata((kind: \"{marker}\", height_mm: height / 1mm)) <quire-marker>#block(image(\"{}\", width: height * {}, height: height, fit: \"contain\"))",
            escape_typst_string(vpath),
            width_mm / height_mm,
        );
        Some(Self {
            position: ornament.position,
            markup,
            height_mm,
        })
    }
}

/// The title's own parts, as Typst markup.
#[derive(Default)]
pub(super) struct TitleParts {
    /// Printed directly above the title. It carries its own trailing gap, because only the
    /// printed page knows whether this title has one.
    pub(super) label: Option<String>,
    pub(super) title: String,
    pub(super) rule: Option<String>,
    /// Printed last, with its own leading gap.
    pub(super) after: Option<String>,
}

/// Stacks a title's parts and its ornament `gap_mm` apart, aligned by the Typst keyword `align`.
///
/// Inside the stack the set gap is the only space between its parts: the body's paragraph and
/// block spacing are zeroed, so a gap of N mm prints N mm between the art's edge and the title's
/// line box (and the same between label, title and rule).
///
/// The ornament never makes the stack taller than the page. It prints at most as tall as the text
/// area behind a title, and above or below one as tall as the other parts leave room for. Without
/// any room it does not print.
pub(super) fn title_stack(
    align: &str,
    gap_mm: f64,
    ornament: Option<&PrintedOrnament>,
    parts: TitleParts,
) -> String {
    use ChapterHeadingOrnamentPosition::{Above, Behind, Below};
    let several = parts.label.is_some() || parts.after.is_some() || parts.rule.is_some();
    let mut stack = Vec::from_iter(parts.label);
    stack.push(parts.title);
    match ornament.map(|ornament| ornament.position) {
        Some(Above) => stack.insert(0, "#ornament".into()),
        Some(Below) => stack.push("#ornament".into()),
        Some(Behind) | None => {}
    }
    if let Some(rule) = parts.rule {
        stack.push(format!("#v({gap_mm}mm)"));
        stack.push(rule);
    }
    stack.extend(parts.after);
    let stack = stack.join("\n        ");
    let aligned = format!(
        "align({align})[\n        #set par(spacing: 0pt)\n        #set block(spacing: 0pt)\n        {stack}\n      ]"
    );
    let Some(PrintedOrnament {
        position,
        markup,
        height_mm,
    }) = ornament
    else {
        return if several {
            format!("#{aligned}")
        } else {
            format!("#align({align})[{stack}]")
        };
    };
    let (room, print) = match position {
        // Centered behind the whole stack in a box as tall as the taller of the two, so it never
        // reaches the running head above or the text below. Words that take several pages break
        // between them, with the ornament on the first.
        Behind => (
            "region.height".to_string(),
            format!(
                "block(width: 100%, height: if words > region.height {{ auto }} else {{ calc.max(words, height) }})[\n          #if height > 0pt {{ place(center + horizon)[{markup}] }}\n          #align(horizon, stack(none))\n        ]"
            ),
        ),
        Above => (
            format!("region.height - words - {gap_mm}mm"),
            format!("stack(if height > 0pt [{markup}#v({gap_mm}mm)])"),
        ),
        Below => (
            format!("region.height - words - {gap_mm}mm"),
            format!("stack(if height > 0pt [#v({gap_mm}mm){markup}])"),
        ),
    };
    format!(
        "#layout(region => {{\n        let stack(ornament) = {aligned}\n        let words = measure(block(width: region.width, stack(none))).height\n        let height = calc.min({height_mm}mm, {room})\n        {print}\n      }})"
    )
}

/// The gap between the parts of a chapter heading.
pub(super) fn heading_gap_mm(layout: &LayoutSpec) -> f64 {
    layout
        .chapter_ornament_gap_mm
        .clamp(CHAPTER_ORNAMENT_GAP_MIN_MM, CHAPTER_ORNAMENT_GAP_MAX_MM)
}

pub(super) fn heading_title_size_pt(layout: &LayoutSpec) -> f64 {
    layout
        .chapter_title_size_pt
        .clamp(CHAPTER_TITLE_SIZE_MIN_PT, CHAPTER_TITLE_SIZE_MAX_PT)
}

/// Whether a chapter heading prints the ornamental rule. An ornament below the title takes its
/// place.
pub(super) fn heading_prints_rule(
    layout: &LayoutSpec,
    ornament: Option<ChapterHeadingOrnamentPosition>,
) -> bool {
    layout.chapter_heading_style == ChapterHeadingStyle::Ornamental
        && ornament != Some(ChapterHeadingOrnamentPosition::Below)
}

/// The size a divider prints its title at. `level` is `1` for an outermost container.
pub(super) fn divider_title_size_pt(level: usize) -> f64 {
    if level == 1 { 18.0 } else { 16.0 }
}

/// A line of a title or end page.
struct PageLine {
    /// The space under the line above it, on top of the space the body sets between two
    /// paragraphs, because the page itself sets none.
    gap_mm: Option<f64>,
    size_pt: f64,
    /// Further arguments of Typst's `text`, with a leading comma.
    style: &'static str,
    text: String,
}

/// The words of a title or end page. Only `after` prints under the page's rule.
pub(super) struct PageWords {
    title: Vec<PageLine>,
    after: Option<PageLine>,
    /// The space over the rule on top of the set gap.
    rule_gap_mm: Option<f64>,
}

impl PageWords {
    pub(super) fn of_title_page(work: &Work, book: &PhysicalBook) -> Self {
        let lines = resolve_title_page_lines(work, book);
        let title = PageLine {
            gap_mm: None,
            size_pt: 20.0,
            style: "",
            text: lines.title,
        };
        let printed = |text: Option<String>| {
            let text = text?.trim().to_string();
            (!text.is_empty()).then_some(text)
        };
        let subtitle = printed(lines.subtitle).map(|text| PageLine {
            gap_mm: Some(4.0),
            size_pt: 12.0,
            style: "",
            text,
        });
        let author = printed(lines.author).map(|text| PageLine {
            gap_mm: Some(12.0),
            size_pt: 11.0,
            style: ", style: \"italic\"",
            text,
        });
        Self {
            title: std::iter::once(title).chain(subtitle).collect(),
            after: author,
            rule_gap_mm: None,
        }
    }

    pub(super) fn of_end_page(work: &Work, book: &PhysicalBook) -> Self {
        let lines = resolve_end_page_lines_for_work(work, book);
        let title = PageLine {
            gap_mm: None,
            size_pt: 16.0,
            style: ", style: \"italic\", tracking: 0.04em",
            text: lines.title,
        };
        let subtitle = lines.subtitle.map(|text| PageLine {
            gap_mm: Some(4.0),
            size_pt: 11.0,
            style: "",
            text,
        });
        Self {
            title: std::iter::once(title).chain(subtitle).collect(),
            after: None,
            // The space of a paragraph, so an end page nobody styled prints as it did before its
            // rule could be set.
            rule_gap_mm: Some(0.0),
        }
    }

    /// The words and `rule`, as the parts of a stack.
    pub(super) fn parts(&self, layout: &LayoutSpec, rule: String) -> TitleParts {
        let gap = |gap_mm: Option<f64>| {
            let paragraph_pt = body_leading_gap_pt(layout);
            gap_mm.map_or_else(String::new, |mm| {
                format!("#v({mm}mm + {paragraph_pt:.3}pt)\n        ")
            })
        };
        let line = |line: &PageLine| {
            format!(
                "{}#text(size: {}pt{})[{}]",
                gap(line.gap_mm),
                line.size_pt,
                line.style,
                escape_typst_markup(&line.text)
            )
        };
        TitleParts {
            label: None,
            title: Vec::from_iter(self.title.iter().map(line)).join("\n        "),
            rule: Some(format!("{}{rule}", gap(self.rule_gap_mm))),
            after: self.after.as_ref().map(line),
        }
    }

    /// The height of the words without the rule, when no line wraps.
    fn height_mm(&self, layout: &LayoutSpec) -> f64 {
        (self.title.iter().chain(&self.after))
            .map(|line| line.size_pt / MM_TO_PT + paragraph_gap_mm(layout, line.gap_mm))
            .sum()
    }
}

fn paragraph_gap_mm(layout: &LayoutSpec, gap_mm: Option<f64>) -> f64 {
    gap_mm.map_or(0.0, |mm| mm + body_leading_gap_pt(layout) / MM_TO_PT)
}

/// The height the box of `ornament` gets where its title takes one line and has no label: the set
/// height, or less on a page without room for it. `None` when the page has no room at all. Any
/// further line leaves an ornament above or below the title less than this, which only the
/// laid-out page can tell. `divider_level` is the level of the divider an ornament of dividers
/// prints on, and `heading_after_text` tells whether a heading can follow text on its page.
pub(crate) fn unwrapped_ornament_height_mm(
    work: &Work,
    book: &PhysicalBook,
    ornament: &TitleOrnament<'_>,
    divider_level: impl FnOnce() -> usize,
    heading_after_text: impl FnOnce() -> bool,
) -> Option<f64> {
    let layout = &book.layout;
    let mut room = body_height_mm(layout);
    if ornament.role == ImageRole::ChapterHeadingOrnament
        && !(layout.chapter_start == ChapterStart::SamePage && heading_after_text())
    {
        room -= layout.chapter_top_space_mm.max(0.0);
    }
    if ornament.position != ChapterHeadingOrnamentPosition::Behind {
        let one_line = |size_pt: f64| size_pt / MM_TO_PT;
        let page = |spec: &PageOrnamentSpec, words: f64, rule_gap_mm| {
            let gap = BOUNDS.page_ornament.gap_mm.clamp(spec.gap_mm);
            let rule = gap + paragraph_gap_mm(layout, rule_gap_mm);
            words + gap + if spec.show_rule { rule } else { 0.0 }
        };
        room -= match ornament.role {
            ImageRole::TitlePageOrnament => {
                let words = PageWords::of_title_page(work, book);
                let height = words.height_mm(layout);
                page(&layout.title_page_ornament, height, words.rule_gap_mm)
            }
            ImageRole::EndPageOrnament => {
                let words = PageWords::of_end_page(work, book);
                let height = words.height_mm(layout);
                page(&layout.end_page_ornament, height, words.rule_gap_mm)
            }
            ImageRole::DividerOrnament => {
                let height = one_line(divider_title_size_pt(divider_level()));
                page(&layout.divider_ornament, height, None)
            }
            _ => {
                let gap = heading_gap_mm(layout);
                let rule = heading_prints_rule(layout, Some(ornament.position));
                one_line(heading_title_size_pt(layout)) + gap + if rule { gap } else { 0.0 }
            }
        };
    }
    let height_mm = ornament.height_mm.min(room);
    (height_mm > 0.0).then_some(height_mm)
}

/// The stack of a title, divider or end page: its words in `parts`, with the ornament that `spec`
/// sets, and the rule of `parts` when `spec` prints one.
pub(super) fn page_stack(
    role: ImageRole,
    spec: &PageOrnamentSpec,
    parts: TitleParts,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) -> String {
    let ornament = spec
        .ornament(role)
        .and_then(|ornament| PrintedOrnament::new(ornament, layout, prepared_assets));
    title_stack(
        "center",
        BOUNDS.page_ornament.gap_mm.clamp(spec.gap_mm),
        ornament.as_ref(),
        TitleParts {
            rule: parts.rule.filter(|_| spec.show_rule),
            ..parts
        },
    )
}

/// Typst code that centers `stack` in the text area. The gaps the stack names are the only space
/// between its parts.
pub(super) fn centered(stack: &str) -> String {
    format!(
        "align(center + horizon)[
        #set text(hyphenate: false)
        #set par(justify: false, first-line-indent: 0pt, spacing: 0pt)
        #set block(spacing: 0pt)
        {stack}
      ]"
    )
}

/// `centered`, on exactly one page however tall the stack is.
pub(super) fn centered_page(stack: &str) -> String {
    format!(
        "block(width: 100%, height: 100%, breakable: false)[
      #{}
    ]",
        centered(stack)
    )
}
