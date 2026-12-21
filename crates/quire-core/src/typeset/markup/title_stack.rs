//! The stack a chapter heading or a divider title prints in: an ornament above, below or behind
//! the title, and a rule under it, with one set gap between the parts.

use std::collections::HashMap;

use super::PreparedAsset;
use super::inlines::escape_typst_string;
use crate::images::{body_width_mm, fit_contain_f64};
use crate::model::{AssetId, ChapterHeadingOrnamentPosition, LayoutSpec, TitleOrnament};

/// An ornament's Typst markup and the height it prints at.
pub(super) struct PrintedOrnament {
    pub(super) position: ChapterHeadingOrnamentPosition,
    markup: String,
    height_mm: f64,
}

impl PrintedOrnament {
    /// `None` when the artwork did not load, so the title prints without it. `marker` is the
    /// `quire-marker` kind that records which page the ornament printed on.
    pub(super) fn new(
        ornament: TitleOrnament<'_>,
        marker: &str,
        layout: &LayoutSpec,
        prepared_assets: &HashMap<AssetId, PreparedAsset>,
    ) -> Option<Self> {
        let pa = prepared_assets.get(ornament.asset)?;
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
pub(super) struct TitleParts {
    /// Printed directly above the title. It carries its own trailing gap, because only the
    /// printed page knows whether this title has one.
    pub(super) label: Option<String>,
    pub(super) title: String,
    pub(super) rule: Option<String>,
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
    let labeled = parts.label.is_some();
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
    let several = labeled || stack.len() > 1;
    let stack = stack.join(&format!("\n        #v({gap_mm}mm)\n        "));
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
