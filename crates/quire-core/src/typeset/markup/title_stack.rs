//! The stack a chapter heading or the words of a title, divider or end page print in: an ornament
//! above, below or behind the title, and a rule under it, with one set gap between the parts.

use std::collections::HashMap;

use super::PreparedAsset;
use super::inlines::escape_typst_string;
use crate::images::{ImageRole, body_width_mm, fit_contain_f64};
use crate::model::bounds::BOUNDS;
use crate::model::{
    AssetId, ChapterHeadingOrnamentPosition, LayoutSpec, PageOrnamentSpec, TitleOrnament,
};

/// An ornament's Typst markup and the height it prints at.
pub(super) struct PrintedOrnament {
    pub(super) position: ChapterHeadingOrnamentPosition,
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
            "#metadata((kind: \"{marker}\")) <quire-marker>#block(image(\"{}\", width: {width_mm}mm, height: {height_mm}mm, fit: \"contain\"))",
            escape_typst_string(vpath)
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
pub(super) fn title_stack(
    align: &str,
    gap_mm: f64,
    ornament: Option<&PrintedOrnament>,
    parts: TitleParts,
) -> String {
    let several = parts.label.is_some() || parts.after.is_some();
    let title = match parts.label {
        Some(label) => format!("{label}\n        {}", parts.title),
        None => parts.title,
    };
    let mut stack = vec![title];
    let mut behind = None;
    if let Some(ornament) = ornament {
        match ornament.position {
            ChapterHeadingOrnamentPosition::Above => stack.insert(0, ornament.markup.clone()),
            ChapterHeadingOrnamentPosition::Below => stack.push(ornament.markup.clone()),
            ChapterHeadingOrnamentPosition::Behind => behind = Some(ornament),
        }
    }
    stack.extend(parts.rule);
    let several = several || stack.len() > 1;
    let mut stack = stack.join(&format!("\n        #v({gap_mm}mm)\n        "));
    if let Some(after) = parts.after {
        stack.push_str("\n        ");
        stack.push_str(&after);
    }
    match behind {
        // The ornament is centered behind the whole stack in a box as tall as the taller of the
        // two, so it never reaches the running head above or the text below.
        Some(PrintedOrnament {
            markup, height_mm, ..
        }) => format!(
            "#layout(region => {{\n        let stack = align({align})[\n        #set par(spacing: 0pt)\n        #set block(spacing: 0pt)\n        {stack}\n        ]\n        block(width: 100%, height: calc.max(measure(block(width: region.width, stack)).height, {height_mm}mm))[\n          #place(center + horizon)[{markup}]\n          #align(horizon)[#stack]\n        ]\n      }})"
        ),
        None if several => format!(
            "#align({align})[\n        #set par(spacing: 0pt)\n        #set block(spacing: 0pt)\n        {stack}\n      ]"
        ),
        None => format!("#align({align})[{stack}]"),
    }
}

/// The stack of a title, divider or end page: its words in `parts`, with the ornament that `spec`
/// sets, and `rule` when `spec` prints one.
pub(super) fn page_stack(
    role: ImageRole,
    spec: &PageOrnamentSpec,
    rule: String,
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
            rule: spec.show_rule.then_some(rule),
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
