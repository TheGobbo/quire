use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use crate::images::{
    FramedImageGeometry, compute_framed_geometry, effective_inline_box_f64, image_mime_to_ext,
    page_artwork_frame_mm, plate_frame_mm_with_caption, prepare_image_for_print,
    validate_image_intrinsic_dims,
};
use crate::model::{
    AssetId, AssetStore, Block, Caption, ChapterHeadingStyle, ChapterStart, DropCapStyle,
    ImageAlignment, ImagePlacement, ImageRotation, ImageSpec, Inline, LayoutSpec, LiteraryNode,
    NodeId, PageArtworkFit, PageArtworkFraming, PageDirection, PageNumberPosition, PhysicalBook,
    TextAlign, TextDirection, TocStyle, Work, image_source_caption, primary_lang_subtag,
};

use super::fonts::{
    FontRegistry, build_font_list_expr, collect_cjk_ext_b_chars, is_cursive_joining_char,
};

/// Prepared virtual asset metadata passed into Typst markup generation.
#[derive(Debug, Clone)]
pub struct PreparedAsset {
    pub vpath: String,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
    /// Intrinsic aspect dimensions (pixels for raster, viewBox units for SVG).
    pub intrinsic_size: Option<(f64, f64)>,
}

impl PreparedAsset {
    pub fn aspect_dims(&self) -> Option<(f64, f64)> {
        self.intrinsic_size.or_else(|| {
            self.width_px
                .zip(self.height_px)
                .map(|(w, h)| (f64::from(w), f64::from(h)))
        })
    }
}

fn format_framed_image_box(vpath: &str, geom: FramedImageGeometry) -> String {
    let escaped = escape_typst_string(vpath);
    let img = format!(
        "#box(width: {:.3}mm, height: {:.3}mm)[#image(\"{escaped}\", width: {:.3}mm, height: {:.3}mm, fit: \"contain\")]",
        geom.pre_rot_w_mm, geom.pre_rot_h_mm, geom.pre_rot_w_mm, geom.pre_rot_h_mm,
    );
    // Rotate with `origin: top + left, reflow: false` so Typst applies a pure rotation around
    // `(0, 0)` without measuring/clamping overflowing boxes against the clipped frame's region.
    let (place_dx, place_dy, rotated) = match geom.rotation {
        ImageRotation::Deg0 => (geom.dx_mm, geom.dy_mm, img),
        ImageRotation::Deg90 => (
            geom.dx_mm + geom.vis_w_mm,
            geom.dy_mm,
            format!("#rotate(90deg, origin: top + left, reflow: false)[{img}]"),
        ),
        ImageRotation::Deg180 => (
            geom.dx_mm + geom.vis_w_mm,
            geom.dy_mm + geom.vis_h_mm,
            format!("#rotate(180deg, origin: top + left, reflow: false)[{img}]"),
        ),
        ImageRotation::Deg270 => (
            geom.dx_mm,
            geom.dy_mm + geom.vis_h_mm,
            format!("#rotate(270deg, origin: top + left, reflow: false)[{img}]"),
        ),
    };
    format!(
        "#box(width: {:.3}mm, height: {:.3}mm, clip: true)[#place(top + left, dx: {place_dx:.3}mm, dy: {place_dy:.3}mm)[{rotated}]]",
        geom.frame_w_mm, geom.frame_h_mm,
    )
}

fn format_page_art_content(
    pa: &PreparedAsset,
    layout: &LayoutSpec,
    framing: &PageArtworkFraming,
) -> (String, bool) {
    let (frame_w, frame_h) = page_artwork_frame_mm(layout, framing.fit);
    let bleed = framing.fit != PageArtworkFit::Margins;
    if let Some((src_w, src_h)) = pa.aspect_dims() {
        let geom = compute_framed_geometry(
            src_w,
            src_h,
            frame_w,
            frame_h,
            framing.fit,
            framing.rotation,
            framing.zoom,
            0.25,
            framing.offset_x,
            framing.offset_y,
        );
        (format_framed_image_box(&pa.vpath, geom), bleed)
    } else {
        let fit_str = match framing.fit {
            PageArtworkFit::Cover => "cover",
            PageArtworkFit::Contain | PageArtworkFit::Margins => "contain",
        };
        let escaped = escape_typst_string(&pa.vpath);
        let img = format!("#image(\"{escaped}\", width: 100%, height: 100%, fit: \"{fit_str}\")");
        let rotated = match framing.rotation.degrees() {
            0 => img,
            deg => format!("#rotate({deg}deg, reflow: true)[{img}]"),
        };
        (
            format!(
                "#box(width: {frame_w:.3}mm, height: {frame_h:.3}mm, clip: true)[#align(center + horizon)[{rotated}]]"
            ),
            bleed,
        )
    }
}

type PreparedAssetsBundle = (
    HashMap<String, Vec<u8>>,
    HashMap<AssetId, PreparedAsset>,
    HashMap<AssetId, String>,
);

pub(super) fn prepare_virtual_assets(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
    filter: Option<&HashSet<AssetId>>,
) -> PreparedAssetsBundle {
    let page_artwork: HashSet<&AssetId> = layout.page_artwork_assets().collect();
    let mut virtual_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut prepared: HashMap<AssetId, PreparedAsset> = HashMap::new();
    let mut bad_assets: HashMap<AssetId, String> = HashMap::new();
    let mut seq = 0usize;

    for store in [work_assets, extra_assets] {
        for (id, asset) in &store.items {
            if prepared.contains_key(id) || bad_assets.contains_key(id) {
                continue;
            }
            if let Some(allowed) = filter
                && !allowed.contains(id)
            {
                continue;
            }
            let spec = image_overrides.get(id).cloned().unwrap_or_default();
            // Hiding a book image inline does not hide it as title, divider or end-page artwork.
            if spec.placement == ImagePlacement::Hidden && !page_artwork.contains(id) {
                continue;
            }
            let dims = match validate_image_intrinsic_dims(&asset.mime, &asset.bytes) {
                Ok(d) => d,
                Err(reason) => {
                    bad_assets.insert(id.clone(), reason);
                    continue;
                }
            };
            let (mime, bytes) = prepare_image_for_print(asset, &spec);
            let ext = image_mime_to_ext(&mime);
            seq += 1;
            let vpath = format!("/assets/a{seq:04}.{ext}");
            let raster_px = dims.raster_px();
            prepared.insert(
                id.clone(),
                PreparedAsset {
                    vpath: vpath.clone(),
                    width_px: raster_px.map(|(w, _)| w),
                    height_px: raster_px.map(|(_, h)| h),
                    intrinsic_size: Some(dims.aspect_dims()),
                },
            );
            virtual_files.insert(vpath, bytes);
        }
    }
    (virtual_files, prepared, bad_assets)
}

pub(super) fn collect_book_needed_assets(
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    let layout = &book.layout;
    if layout.include_title_page
        && let Some(ref tp) = layout.title_page_asset
    {
        ids.insert(tp.clone());
    }
    if layout.include_end_page
        && let Some(ref ep) = layout.end_page_asset
    {
        ids.insert(ep.clone());
    }
    for asset_id in layout.divider_page_assets.values() {
        ids.insert(asset_id.clone());
    }
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    for node in nodes {
        if let Some(ov) = layout.chapter_overrides.get(&node.id)
            && let Some(ref dc) = ov.drop_cap_asset
        {
            ids.insert(dc.clone());
        }
        collect_block_assets(&node.blocks, &mut ids);
    }
    ids
}

pub(super) fn collect_needed_assets(node: &LiteraryNode, layout: &LayoutSpec) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let Some(ov) = layout.chapter_overrides.get(&node.id)
        && let Some(ref dc) = ov.drop_cap_asset
    {
        ids.insert(dc.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    collect_block_assets(&node.blocks, &mut ids);
    ids
}

fn collect_block_assets(blocks: &[Block], out: &mut HashSet<AssetId>) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                out.insert(asset_id.clone());
            }
            Block::BlockQuote(inner) => collect_block_assets(inner, out),
            _ => {}
        }
    }
}

/// Generates clean, self-contained Typst markup (zero external Typst packages).
pub fn generate_typst_source(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> String {
    generate_typst_source_with_options(
        work,
        book,
        nodes,
        prepared_assets,
        image_overrides,
        true,
        None,
        &BTreeSet::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn generate_typst_source_with_options(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    emit_dividers: bool,
    fonts: Option<&FontRegistry>,
    continued_containers: &BTreeSet<NodeId>,
) -> String {
    let l = &book.layout;
    let mut out = String::with_capacity(64 * 1024);

    let header_left = book
        .author_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| work.metadata.authors.first().map(String::as_str))
        .unwrap_or(&book.title);

    let min_numbered_page: usize = if l.include_title_page { 3 } else { 1 };
    let cost_pct = if l.widow_orphan_control { "100%" } else { "0%" };

    // Determine whether this book spans literary containers (Volume / Part / Book).
    // When containers exist, they print as divider pages at heading level 1..depth,
    // and each chapter prints at its own `ancestor_depth + 1` so uneven nesting stays accurate.
    let max_container_depth = if emit_dividers {
        nodes
            .iter()
            .map(|n| work.ancestor_titles(n.id).len())
            .max()
            .unwrap_or(0)
            .min(2)
    } else {
        0
    };

    let header_body = build_header_snippet(l, header_left, &book.title);
    let footer_body = build_footer_snippet(l);
    let heading_rules = build_heading_rules(l);

    // Explicit `top-edge: 0.72em, bottom-edge: -0.28em` locks Typst's line box height to
    // EXACTLY 1.00em (`font_size_pt`), so `par.leading = leading_pt - font_size_pt` produces
    // true baseline-to-baseline pitch equal to `leading_pt` regardless of font metrics.
    let leading_gap = (l.leading_pt - l.font_size_pt).max(0.0);
    let binding_str = match l.page_direction {
        PageDirection::Ltr => "left",
        PageDirection::Rtl => "right",
    };
    let text_dir_str = match l.text_direction {
        TextDirection::Ltr => "ltr",
        TextDirection::Rtl => "rtl",
    };
    let typst_lang = sanitize_typst_lang(work.effective_language());
    let ext_b_chars = collect_cjk_ext_b_chars(nodes);
    let font_expr = build_font_list_expr(
        l.font_family.trim(),
        work.effective_language(),
        fonts,
        &ext_b_chars,
    );

    let _ = writeln!(
        out,
        r#"#set document(title: "{title}")
// Helper: returns true strictly on empty verso pages inserted by `#pagebreak(to: "odd")`.
#let quire-is-blank-page() = {{
  let prev = query(selector(<quire-bg>).before(here()))
  let next = query(selector(<quire-bg>).after(here()))
  (
    prev.len() > 0
    and prev.last().value == "start"
    and prev.last().location().page() < here().page()
    and next.len() > 0
    and next.first().location().page() > here().page()
  )
}}

#let quire-is-toc-page() = {{
  let starts = query(selector(<quire-toc-start>).before(here()))
  let ends = query(selector(<quire-toc-end>).after(here()))
  (
    starts.len() > 0
    and ends.len() > 0
    and starts.last().location().page() <= here().page()
    and ends.first().location().page() >= here().page()
  )
}}

#let quire-is-plate-page() = {{
  let plates = query(selector(<quire-plate>))
  plates.any(el => el.location().page() == here().page())
}}

#let quire-is-divider-page() = {{
  let divs = query(selector(<quire-divider-page>))
  divs.any(el => el.location().page() == here().page())
}}

#let quire-is-chapter-open-page() = {{
  let starts = query(selector(<quire-chapter-top>))
  starts.any(el => el.location().page() == here().page())
}}

#set page(
  width: {w}mm,
  height: {h}mm,
  binding: {binding},
  margin: (inside: {mi}mm, outside: {mo}mm, top: {mt}mm, bottom: {mb}mm),
  header-ascent: 28%,
  footer-descent: 32%,
  header: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() or quire-is-plate-page() or quire-is-divider-page() or quire-is-toc-page() or quire-is-chapter-open-page() {{ return }}
    {header_body}
  }},
  footer: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() or quire-is-plate-page() or quire-is-divider-page() {{ return }}
    {footer_body}
  }},
)
#set text(
  font: {font_expr},
  size: {size}pt,
  dir: {text_dir},
  top-edge: 0.72em,
  bottom-edge: -0.28em,
  lang: "{lang}",
  hyphenate: {hyphenate},
  costs: (widow: {cost_pct}, orphan: {cost_pct}),
)
#set par(
  justify: {justify},
  leading: {leading_gap:.3}pt,
  spacing: {leading_gap:.3}pt,
  first-line-indent: (amount: {indent}em, all: true),
)
#set smartquote(enabled: false)
{heading_rules}

// Lightweight horizontal ruby (furigana) helper with zero context/layout passes.
#let quire-ruby(base, rt) = box(baseline: 0.28em)[
  #set text(hyphenate: false)
  #stack(
    dir: ttb,
    spacing: 0.05em,
    align(center)[#text(size: 0.46em, top-edge: "ascender", bottom-edge: "baseline")[#rt]],
    align(center)[#base],
  )
]

// Pure-Typst drop-cap wrapper preserving inline styling, exact line-height alignment, and next-paragraph indent.
#let quire-dropcap(cap, lines: 3, gap: 2mm, tokens) = layout(avail => {{
  let cap-h = {leading}pt * (lines - 1) + {size}pt * 0.72
  let cap-box = box(height: cap-h, cap)
  let cap-w = measure(cap-box).width
  let narrow-w = calc.max(12pt, avail.width - cap-w - gap)
  let wrapped = ()
  let idx = 0
  for _ in range(lines) {{
    if idx >= tokens.len() {{ break }}
    let cur-plain = tokens.at(idx).at(0)
    let cur-content = tokens.at(idx).at(1)
    idx += 1
    while idx < tokens.len() {{
      let cand-plain = cur-plain + " " + tokens.at(idx).at(0)
      if measure(cand-plain).width <= narrow-w {{
        cur-plain = cand-plain
        cur-content = [#cur-content #tokens.at(idx).at(1)]
        idx += 1
      }} else {{
        break
      }}
    }}
    wrapped.push(cur-content)
  }}
  let has-rest = idx < tokens.len()
  block(above: 0pt, below: if has-rest {{ {leading_gap:.3}pt }} else {{ {leading_gap:.3}pt }})[
    #grid(
      columns: (cap-w, gap, 1fr),
      align: (top + start, top, top + start),
      cap-box,
      [],
      {{
        set par(first-line-indent: 0pt, justify: {justify}, leading: {leading_gap:.3}pt, spacing: 0pt)
        for (i, ln) in wrapped.enumerate() {{
          ln
          if i + 1 < wrapped.len() or has-rest {{
            linebreak(justify: {justify})
          }}
        }}
      }}
    )
  ]
  if has-rest {{
    let rest-items = tokens.slice(idx).map(t => t.at(1))
    par(first-line-indent: 0pt, justify: {justify})[#rest-items.join([ ])]
  }}
}})

// Full-page custom artwork helper (bleed places on trim box; margins places inside page margins).
#let quire-full-page-art(content, bleed: true, extra: none) = block(width: 100%, height: 100%, breakable: false)[
  #if extra != none {{ place(top + left)[#extra] }}
  #if bleed {{
    context {{
      let even = calc.even(here().page())
      let left-m = if {rtl_pages} {{ if even {{ {mi}mm }} else {{ {mo}mm }} }} else {{ if even {{ {mo}mm }} else {{ {mi}mm }} }}
      place(top + left, dx: -left-m, dy: -{mt}mm, content)
    }}
  }} else {{
    place(top + left, content)
  }}
]
"#,
        title = escape_typst_string(&book.title),
        w = l.trim_width_mm,
        h = l.trim_height_mm,
        binding = binding_str,
        rtl_pages = l.page_direction == PageDirection::Rtl,
        mi = l.margin_inner_mm,
        mo = l.margin_outer_mm,
        mt = l.margin_top_mm,
        mb = l.margin_bottom_mm,
        min_p = min_numbered_page,
        header_body = header_body,
        footer_body = footer_body,
        font_expr = font_expr,
        size = l.font_size_pt,
        text_dir = text_dir_str,
        lang = typst_lang,
        hyphenate = l.hyphenate,
        cost_pct = cost_pct,
        justify = l.justify,
        leading = l.leading_pt,
        leading_gap = leading_gap,
        indent = l.indent_em,
        heading_rules = heading_rules,
    );

    if l.include_title_page {
        if let Some(ref tp_id) = l.title_page_asset
            && let Some(pa) = prepared_assets.get(tp_id)
        {
            let (content, bleed) = format_page_art_content(pa, l, &l.title_page_framing);
            let _ = writeln!(
                out,
                "#metadata(true) <quire-plate>\n#metadata((kind: \"title-page\")) <quire-marker>\n#quire-full-page-art([{content}], bleed: {bleed})\n",
            );
        } else {
            let _ = writeln!(
                out,
                r#"#metadata((kind: "title-page")) <quire-marker>
#align(center + horizon)[
  #set text(hyphenate: false)
  #set par(justify: false, first-line-indent: 0pt)
  #text(size: 20pt)[{title}]
  {subtitle}
  #v(12mm)
  #text(size: 11pt, style: "italic")[{author}]
]
"#,
                title = escape_typst_markup(&book.title),
                subtitle = book
                    .subtitle
                    .as_deref()
                    .map(|s| format!("#v(4mm)\n  #text(size: 12pt)[{}]", escape_typst_markup(s)))
                    .unwrap_or_default(),
                author = escape_typst_markup(header_left),
            );
        }
    }

    if book.toc.enabled {
        emit_recto_break(&mut out);
        out.push_str("#metadata(true) <quire-toc-start>\n");
        out.push_str("#metadata(true) <quire-chapter-top>\n");
        emit_toc(&mut out, &book.toc, max_container_depth > 0);
        out.push_str("#metadata(true) <quire-toc-end>\n");
    }

    let mut active_ancestors: Vec<(NodeId, String)> = Vec::new();
    let mut emitted_any_body = l.include_title_page || book.toc.enabled;

    for (idx, node) in nodes.iter().enumerate() {
        let ancestors: Vec<(NodeId, String)> = if emit_dividers {
            work.ancestor_containers(node.id)
                .into_iter()
                .take(max_container_depth)
                .collect()
        } else {
            Vec::new()
        };

        // Emit half-title divider pages whenever we enter a new literary Volume / Part / Book.
        let mut common = 0usize;
        while common < active_ancestors.len()
            && common < ancestors.len()
            && active_ancestors[common].0 == ancestors[common].0
        {
            common += 1;
        }
        let mut just_emitted_divider = false;
        // A container continued from an earlier physical book gets no second divider page, only
        // an invisible outline entry so the TOC keeps its Volume > Chapter nesting. The entry
        // goes onto the next page this loop opens, so its TOC page number is not the TOC's own.
        let mut continued_headings = String::new();
        for (lvl_idx, (anc_id, title)) in ancestors.iter().enumerate().skip(common) {
            if continued_containers.contains(anc_id) {
                let _ = writeln!(
                    continued_headings,
                    "#place(hide[#heading(level: {}, outlined: true)[{}] <quire-part-heading-hidden>])",
                    lvl_idx + 1,
                    escape_typst_markup(title),
                );
                continue;
            }
            emit_divider_page(
                &mut out,
                *anc_id,
                title,
                lvl_idx + 1,
                emitted_any_body,
                l,
                prepared_assets,
                &std::mem::take(&mut continued_headings),
            );
            emitted_any_body = true;
            just_emitted_divider = true;
        }
        let node_chapter_level = if emit_dividers {
            (ancestors.len() + 1).min(3)
        } else {
            1
        };
        active_ancestors = ancestors;

        emit_chapter(
            &mut out,
            node,
            node_chapter_level,
            emitted_any_body,
            idx > 0 && !just_emitted_divider,
            l,
            prepared_assets,
            image_overrides,
            &continued_headings,
        );
        emitted_any_body = true;
    }

    if emit_dividers && l.include_end_page {
        emit_end_page(&mut out, book, emitted_any_body, prepared_assets);
    }

    out
}

pub(super) fn resolve_end_page_lines(book: &PhysicalBook) -> (String, Option<String>) {
    let custom_title = book
        .layout
        .end_page_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let custom_sub = book
        .layout
        .end_page_subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if let Some(t) = custom_title {
        (t, custom_sub)
    } else if let Some(sub) = book
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (
            format!("End of {sub}"),
            custom_sub.or_else(|| Some(book.title.clone())),
        )
    } else {
        (format!("End of {}", book.title), custom_sub)
    }
}

/// `page_prelude` is out-of-flow markup placed on the divider page (outline entries of
/// containers continued from an earlier physical book).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_divider_page(
    out: &mut String,
    node_id: NodeId,
    title: &str,
    heading_lvl: usize,
    after_preceding_content: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    page_prelude: &str,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    out.push_str("#metadata(true) <quire-divider-page>\n");
    out.push_str("#metadata(true) <quire-chapter-top>\n");
    out.push_str(page_prelude);
    let _ = writeln!(
        out,
        "#metadata((kind: \"divider-page\", id: {}, title: \"{}\")) <quire-marker>",
        node_id.0,
        escape_typst_string(title),
    );
    if let Some(aid) = layout.divider_page_assets.get(&node_id)
        && let Some(pa) = prepared_assets.get(aid)
    {
        let default_framing = PageArtworkFraming::default();
        let framing = layout
            .divider_page_framings
            .get(&node_id)
            .unwrap_or(&default_framing);
        let (content, bleed) = format_page_art_content(pa, layout, framing);
        let _ = writeln!(
            out,
            "#quire-full-page-art([{content}], bleed: {bleed}, extra: hide[#heading(level: {heading_lvl}, outlined: true)[{}] <quire-part-heading-hidden>])\n",
            escape_typst_markup(title),
        );
    } else {
        let _ = writeln!(
            out,
            "#heading(level: {heading_lvl})[{}] <quire-part-heading>\n",
            escape_typst_markup(title)
        );
    }
}

fn emit_end_page(
    out: &mut String,
    book: &PhysicalBook,
    after_preceding_content: bool,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    let (end_title, end_sub) = resolve_end_page_lines(book);
    out.push_str("#metadata(true) <quire-divider-page>\n");
    out.push_str("#metadata(true) <quire-chapter-top>\n");
    let _ = writeln!(
        out,
        "#metadata((kind: \"end-page\", title: \"{}\")) <quire-marker>",
        escape_typst_string(&end_title),
    );
    if let Some(ref aid) = book.layout.end_page_asset
        && let Some(pa) = prepared_assets.get(aid)
    {
        let (content, bleed) =
            format_page_art_content(pa, &book.layout, &book.layout.end_page_framing);
        let _ = writeln!(out, "#quire-full-page-art([{content}], bleed: {bleed})\n",);
    } else {
        let sub_markup = end_sub
            .as_deref()
            .map(|s| format!("#v(4mm)\n    #text(size: 11pt)[{}]", escape_typst_markup(s)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            r#"#block(width: 100%, height: 100%, breakable: false)[
  #align(center + horizon)[
    #set text(hyphenate: false)
    #set par(justify: false, first-line-indent: 0pt)
    #text(size: 16pt, style: "italic", tracking: 0.04em)[{title}]
    {sub_markup}
    #v(5mm)
    #line(length: 28mm, stroke: 0.45pt)
  ]
]
"#,
            title = escape_typst_markup(&end_title),
        );
    }
}

fn emit_recto_break(out: &mut String) {
    out.push_str("#metadata(\"start\") <quire-bg>\n");
    out.push_str("#pagebreak(to: \"odd\", weak: true)\n");
    out.push_str("#metadata(\"end\") <quire-bg>\n");
}

fn emit_toc(out: &mut String, toc: &crate::model::TocConfig, has_containers: bool) {
    let title = escape_typst_markup(&toc.title);
    let depth = toc.depth.clamp(1, 3);
    let bold_l1 = if has_containers && depth >= 2 {
        "  #show outline.entry.where(level: 1): set text(weight: \"bold\")\n"
    } else {
        ""
    };
    // Custom outline.entry show rules avoid Typst's built-in `it.inner()`, which injects
    // U+2060 (Word Joiner) before every page number and U+202B/U+202C bidi controls in RTL
    // into the PDF text layer. A 2-column `(1fr, auto)` grid isolates body and page number
    // across LTR/RTL and multi-line wrapping without invisible formatting characters.
    let dotted_entry = "  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), grid(columns: (1fr, auto), column-gutter: 0.35em, align: (start + bottom, end + bottom), [#it.body()#h(0.25em, weak: true)#box(width: 1fr, it.fill)], it.page())))\n";
    let clean_entry = "  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), grid(columns: (1fr, auto), column-gutter: 0.8em, align: (start + bottom, end + bottom), it.body(), it.page())))\n";
    match toc.style {
        TocStyle::Classic => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}{dotted_entry}  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Clean => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}{clean_entry}  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Compact => {
            let _ = writeln!(
                out,
                "#[\n  #set text(size: 8.8pt)\n  #set par(first-line-indent: 0pt, justify: false, leading: 2.2pt, spacing: 2.4pt)\n{bold_l1}{dotted_entry}  #outline(title: [{title}], depth: {depth}, indent: 0.9em)\n]\n"
            );
        }
    }
}

pub(super) fn sanitize_typst_lang(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "en".to_string();
    };
    let primary = primary_lang_subtag(raw);
    let mapped = match primary.as_str() {
        "eng" => "en",
        "ara" => "ar",
        "heb" | "iw" => "he",
        "jpn" => "ja",
        "zho" | "chi" => "zh",
        "kor" => "ko",
        "pol" => "pl",
        "ell" | "gre" => "el",
        "ben" => "bn",
        "tha" => "th",
        "fra" | "fre" => "fr",
        "deu" | "ger" => "de",
        "spa" => "es",
        "por" => "pt",
        "ita" => "it",
        "rus" => "ru",
        "fas" | "per" => "fa",
        "urd" => "ur",
        "yid" | "ji" => "yi",
        "in" => "id",
        other => other,
    };
    if !mapped.is_empty() && mapped.parse::<typst::text::Lang>().is_ok() {
        mapped.to_string()
    } else {
        "en".to_string()
    }
}

pub(super) fn build_header_snippet(l: &LayoutSpec, header_left: &str, book_title: &str) -> String {
    let left_txt = escape_typst_markup(header_left);
    let right_txt = escape_typst_markup(book_title);
    let rtl_pages = l.page_direction == PageDirection::Rtl;
    let rtl_text = l.text_direction == TextDirection::Rtl;

    // Physical outer alignment:
    // - Left-bound (`ltr`): even pages have outer = left, odd pages have outer = right.
    // - Right-bound (`rtl`): even pages have outer = right, odd pages have outer = left.
    let (even_outer, odd_outer) = if rtl_pages {
        ("right", "left")
    } else {
        ("left", "right")
    };
    let (even_inner, odd_inner) = if rtl_pages {
        ("left", "right")
    } else {
        ("right", "left")
    };

    match (l.running_headers, l.page_number_position) {
        (false, PageNumberPosition::TopOuter) => format!(
            "set text(size: 8.5pt)\n    if calc.even(p) {{ align({even_outer})[#p] }} else {{ align({odd_outer})[#p] }}"
        ),
        (false, _) => String::new(),
        (true, PageNumberPosition::TopOuter) => {
            // In Typst, `grid` places column 0 on the start edge (left in LTR text, right in RTL text).
            let even_folio_first = (even_outer == "left") != rtl_text;
            let odd_folio_first = (odd_outer == "left") != rtl_text;
            let even_row = if even_folio_first {
                format!("grid(columns: (auto, 1fr), [#p], align({even_inner})[#emph[{left_txt}]])")
            } else {
                format!("grid(columns: (1fr, auto), align({even_inner})[#emph[{left_txt}]], [#p])")
            };
            let odd_row = if odd_folio_first {
                format!("grid(columns: (auto, 1fr), [#p], align({odd_inner})[#emph[#title]])")
            } else {
                format!("grid(columns: (1fr, auto), align({odd_inner})[#emph[#title]], [#p])")
            };
            format!(
                r#"set text(size: 8pt)
    if calc.even(p) {{
      {even_row}
    }} else {{
      let ch = query(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)).before(here()))
      let title = if ch.len() > 0 {{ ch.last().body }} else {{ [{right_txt}] }}
      {odd_row}
    }}"#
            )
        }
        (true, _) => format!(
            r#"set text(size: 8pt, style: "italic")
    if calc.even(p) {{
      align({even_outer})[{left_txt}]
    }} else {{
      let ch = query(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)).before(here()))
      if ch.len() > 0 {{ align({odd_outer})[#ch.last().body] }} else {{ align({odd_outer})[{right_txt}] }}
    }}"#
        ),
    }
}

pub(super) fn build_footer_snippet(l: &LayoutSpec) -> String {
    let (even_outer, odd_outer) = if l.page_direction == PageDirection::Rtl {
        ("right", "left")
    } else {
        ("left", "right")
    };
    match l.page_number_position {
        PageNumberPosition::BottomCenter => {
            "set text(size: 8.5pt)\n    align(center)[#p]".to_string()
        }
        PageNumberPosition::BottomOuter => format!(
            "set text(size: 8.5pt)\n    if calc.even(p) {{ align({even_outer})[#p] }} else {{ align({odd_outer})[#p] }}"
        ),
        PageNumberPosition::TopOuter => {
            "if not quire-is-chapter-open-page() { return }\n    set text(size: 8.5pt)\n    align(center)[#p]"
                .to_string()
        }
    }
}

pub(super) fn build_heading_rules(l: &LayoutSpec) -> String {
    // Disambiguate Part/Volume/Book divider pages (`<quire-part-heading>`) from fresh-page
    // chapter headings (`<quire-chapter-heading>`) and mid-page same_page continuation headings
    // (`<quire-chapter-heading-flow>`). Folding `chapter_top_space_mm` into the fresh-page heading
    // block's top inset with `sticky: false` prevents a tall unbreakable opening illustration from
    // pushing the chapter heading off its odd recto page while leaving a blank `#v(...)` behind.
    let top_sink = l.chapter_top_space_mm.max(0.0);
    let chapter_inner = |is_flow: bool| -> String {
        let sticky = if is_flow { "true" } else { "false" };
        let inset_part = if !is_flow && top_sink > 0.01 {
            format!(", inset: (top: {top_sink:.2}mm)")
        } else {
            String::new()
        };
        match l.chapter_heading_style {
            ChapterHeadingStyle::Centered => format!(
                r#"block(above: 0pt, below: 8mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(center)[#text(size: 15pt, weight: "regular", tracking: 0.04em)[#it.body]]
    ]"#
            ),
            ChapterHeadingStyle::Left => format!(
                r#"block(above: 0pt, below: 7mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(start)[#text(size: 15pt, weight: "semibold", tracking: 0.02em)[#it.body]]
    ]"#
            ),
            ChapterHeadingStyle::Ornamental => format!(
                r#"block(above: 0pt, below: 8mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(center)[
        #text(size: 15pt, weight: "regular", tracking: 0.05em)[#it.body]
        #v(2.5mm)
        #line(length: 28mm, stroke: 0.45pt)
      ]
    ]"#
            ),
        }
    };
    let chapter_fresh = chapter_inner(false);
    let chapter_flow = chapter_inner(true);

    let mut rules = format!(
        r#"#show heading.where(outlined: true): it => {{
  if it.has("label") and it.label == <quire-part-heading-hidden> {{
    box(width: 0pt, height: 0pt)[]
  }} else if it.has("label") and it.label == <quire-part-heading> {{
    let sz = if it.level == 1 {{ 18pt }} else {{ 16pt }}
    block(width: 100%, height: 100%, breakable: false)[
      #align(center + horizon)[
        #set text(hyphenate: false)
        #set par(justify: false, first-line-indent: 0pt)
        #text(size: sz, weight: "regular", tracking: 0.06em)[#it.body]
        #v(4mm)
        #line(length: 34mm, stroke: 0.5pt)
      ]
    ]
  }} else if it.has("label") and it.label == <quire-chapter-heading-flow> {{
    {chapter_flow}
  }} else {{
    {chapter_fresh}
  }}
}}
#show heading.where(level: 1, outlined: false): it => block(above: 0pt, below: 8mm, width: 100%, sticky: true)[
  #set text(hyphenate: false)
  #set par(justify: false, first-line-indent: 0pt)
  #align(center)[#text(size: 15pt, weight: "regular", tracking: 0.04em)[#it.body]]
]
"#
    );

    // In-chapter subheadings (always sticky so headings never strand alone at page bottom).
    for sub in 2..=6 {
        let sz = if sub <= 2 { "11.5pt" } else { "10.5pt" };
        let _ = writeln!(
            rules,
            r#"#show heading.where(level: {sub}, outlined: false): it => block(above: 5mm, below: 2.5mm, width: 100%, sticky: true)[
  #set par(justify: false, first-line-indent: 0pt)
  #text(size: {sz}, weight: "semibold")[#it.body]
]"#
        );
    }

    rules
}

/// `page_prelude` is out-of-flow markup placed where the chapter opens (outline entries of
/// containers continued from an earlier physical book).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_chapter(
    out: &mut String,
    node: &LiteraryNode,
    chapter_level: usize,
    after_preceding_content: bool,
    same_page_continuation: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    page_prelude: &str,
) {
    let starts_fresh_page = match layout.chapter_start {
        ChapterStart::Recto => {
            if after_preceding_content {
                emit_recto_break(out);
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
            true
        }
        ChapterStart::NextPage => {
            if after_preceding_content {
                out.push_str("#pagebreak(weak: true)\n");
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
            true
        }
        ChapterStart::SamePage => {
            if after_preceding_content && !same_page_continuation {
                emit_recto_break(out);
                out.push_str("#metadata(true) <quire-chapter-top>\n");
                true
            } else if same_page_continuation {
                let _ = writeln!(
                    out,
                    "#v({:.2}mm, weak: true)",
                    layout.chapter_break_space_mm.max(2.0)
                );
                false
            } else {
                out.push_str("#metadata(true) <quire-chapter-top>\n");
                true
            }
        }
    };

    out.push_str(page_prelude);

    let override_cfg = layout.chapter_overrides.get(&node.id);
    let has_override = override_cfg
        .map(|o| o.leading_delta_pt.abs() > 1e-6 || o.tracking_em.abs() > 1e-6)
        .unwrap_or(false);

    if has_override {
        out.push_str("#[\n");
        if let Some(ov) = override_cfg {
            if ov.leading_delta_pt.abs() > 1e-6 {
                let gap = (layout.leading_pt + ov.leading_delta_pt - layout.font_size_pt).max(0.0);
                let _ = writeln!(out, "#set par(leading: {gap:.3}pt, spacing: {gap:.3}pt)");
            }
            if ov.tracking_em.abs() > 1e-6 {
                let _ = writeln!(out, "#set text(tracking: {:.4}em)", ov.tracking_em);
            }
        }
    }

    let _ = writeln!(
        out,
        "#metadata((kind: \"chapter-start\", id: {})) <quire-marker>",
        node.id.0
    );
    let heading_label = if starts_fresh_page {
        "<quire-chapter-heading>"
    } else {
        "<quire-chapter-heading-flow>"
    };
    let _ = writeln!(
        out,
        "#heading(level: {chapter_level})[{}] {heading_label}\n",
        escape_typst_markup(&node.title)
    );

    let kwn_set = layout.keep_with_next_blocks.get(&node.id);
    let eff_par_gap = (layout.leading_pt + override_cfg.map_or(0.0, |o| o.leading_delta_pt)
        - layout.font_size_pt)
        .max(0.0);
    let mut drop_cap_applied = false;
    let mut suppress_next_indent = true;
    let mut bi = 0usize;
    while bi < node.blocks.len() {
        let block = &node.blocks[bi];
        let keep_with_next = kwn_set.is_some_and(|s| s.contains(&bi));
        if !drop_cap_applied
            && let Block::Paragraph {
                content: inlines,
                align: None,
            } = block
        {
            let mut drop_buf = String::new();
            if try_emit_drop_cap_paragraph(
                &mut drop_buf,
                inlines,
                layout,
                override_cfg,
                prepared_assets,
            ) {
                if keep_with_next {
                    let breakable = block.word_count() > 40;
                    let _ = writeln!(
                        out,
                        "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                    );
                    out.push_str(&drop_buf);
                    out.push_str("]\n\n");
                } else {
                    out.push_str(&drop_buf);
                }
                drop_cap_applied = true;
                suppress_next_indent = false;
                bi += 1;
                continue;
            }
            drop_cap_applied = true;
        }

        // Consume a paired "Fig. N" paragraph even when overridden, so it never prints twice.
        if let Block::Image { asset_id, alt, .. } = block {
            let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
            let source = image_source_caption(&node.blocks, bi);
            let consumed_caption = spec.placement != ImagePlacement::Hidden
                && matches!(source, Some(Caption::Paired(_)));
            // A consumed caption prints inside the image block, so a keep-with-next flag set on
            // the caption paragraph belongs to that block too.
            let sticky = keep_with_next
                || (consumed_caption && kwn_set.is_some_and(|s| s.contains(&(bi + 1))));
            emit_image_block(
                out,
                asset_id,
                alt,
                spec.resolve_caption(source),
                &spec,
                layout,
                prepared_assets,
                sticky,
            );
            suppress_next_indent = false;
            bi += if consumed_caption { 2 } else { 1 };
            continue;
        }

        match block {
            Block::Paragraph {
                content: inlines,
                align,
            } => {
                if keep_with_next {
                    let breakable = block.word_count() > 40;
                    let _ = writeln!(
                        out,
                        "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                    );
                    emit_paragraph(out, inlines, *align, suppress_next_indent);
                    out.push_str("]\n\n");
                } else {
                    emit_paragraph(out, inlines, *align, suppress_next_indent);
                }
                suppress_next_indent = false;
            }
            Block::Heading {
                level,
                content,
                align,
            } => {
                emit_heading(out, *level, content, *align, chapter_level);
                suppress_next_indent = true;
            }
            Block::SceneBreak => {
                emit_scene_break(out, layout, prepared_assets, keep_with_next);
                suppress_next_indent = true;
            }
            _ => {
                emit_block(
                    out,
                    block,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                );
                suppress_next_indent = false;
            }
        }
        bi += 1;
    }

    let _ = writeln!(
        out,
        "#metadata((kind: \"chapter-end\", id: {})) <quire-marker>\n",
        node.id.0
    );

    if has_override {
        out.push_str("]\n");
    }
}

fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    override_cfg: Option<&crate::model::ChapterOverride>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) -> bool {
    let cap_cfg: Option<(String, u8, f64)> =
        if let Some(asset_id) = override_cfg.and_then(|o| o.drop_cap_asset.as_ref()) {
            prepared_assets.get(asset_id).map(|pa| {
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    3,
                    2.0,
                )
            })
        } else {
            None
        };

    let Some((initial_letter, tokens)) = extract_drop_cap_tokens(inlines) else {
        return false;
    };
    // Never break a cursive-joining initial letter (e.g. Arabic/Syriac) away from its word.
    if is_cursive_joining_char(initial_letter) || tokens.len() < 5 {
        return false;
    }

    let (cap_expr, lines, gap_mm) = if let Some(cfg) = cap_cfg {
        cfg
    } else {
        match &layout.drop_cap {
            DropCapStyle::None => return false,
            DropCapStyle::Typographic {
                font_family,
                lines,
                gap_mm,
            } => {
                let font = font_family.as_deref().unwrap_or(&layout.font_family);
                let lines = (*lines).clamp(2, 5);
                let cap_h = layout.leading_pt * f64::from(lines - 1) + layout.font_size_pt * 0.72;
                let cap_size = cap_h / 0.70;
                (
                    format!(
                        "text(font: \"{}\", size: {:.2}pt, top-edge: \"cap-height\", bottom-edge: \"baseline\")[{}]",
                        escape_typst_string(font),
                        cap_size,
                        escape_typst_markup(&initial_letter.to_string())
                    ),
                    lines,
                    *gap_mm,
                )
            }
            DropCapStyle::WoodcutImages {
                assets_by_letter,
                lines,
                gap_mm,
            } => {
                let Some(asset_id) = assets_by_letter.get(&initial_letter) else {
                    return false;
                };
                let Some(pa) = prepared_assets.get(asset_id) else {
                    return false;
                };
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    (*lines).clamp(2, 5),
                    *gap_mm,
                )
            }
        }
    };

    // Scale drop-cap lines down gently on very short opening paragraphs so they wrap cleanly.
    let eff_lines = if tokens.len() < 12 {
        lines.min(2)
    } else {
        lines
    };

    let _ = write!(
        out,
        "#quire-dropcap({cap_expr}, lines: {eff_lines}, gap: {gap_mm:.2}mm, ("
    );
    for (plain_tok, markup_tok) in &tokens {
        let _ = write!(
            out,
            "(\"{}\", [{}]), ",
            escape_typst_string(plain_tok),
            markup_tok
        );
    }
    out.push_str("))\n\n");
    true
}

/// Extracts the leading alphabetic drop-cap letter and preserves inline emphasis/strong
/// formatting across every remaining word token as `(plain_for_measure, typst_markup)`.
fn extract_drop_cap_tokens(inlines: &[Inline]) -> Option<(char, Vec<(String, String)>)> {
    let mut initial: Option<char> = None;
    let mut aborted = false;
    let mut tokens: Vec<(String, String)> = Vec::new();
    let mut cur_plain = String::new();
    let mut cur_markup = String::new();

    fn flush(cur_plain: &mut String, cur_markup: &mut String, tokens: &mut Vec<(String, String)>) {
        if !cur_plain.is_empty() || !cur_markup.is_empty() {
            tokens.push((std::mem::take(cur_plain), std::mem::take(cur_markup)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        inlines: &[Inline],
        em: bool,
        strong: bool,
        initial: &mut Option<char>,
        aborted: &mut bool,
        cur_plain: &mut String,
        cur_markup: &mut String,
        tokens: &mut Vec<(String, String)>,
    ) {
        for inline in inlines {
            if *aborted {
                return;
            }
            match inline {
                Inline::Text(s) => {
                    let mut chars = s.chars().peekable();
                    if initial.is_none() {
                        while chars.peek().is_some_and(|c| c.is_whitespace()) {
                            chars.next();
                        }
                        if let Some(first) = chars.next() {
                            if first.is_alphabetic() {
                                *initial = Some(first.to_ascii_uppercase());
                                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                                    chars.next();
                                }
                            } else {
                                *aborted = true;
                                return;
                            }
                        }
                    }
                    let mut seg = String::new();
                    let push_seg =
                        |seg: &mut String, cur_plain: &mut String, cur_markup: &mut String| {
                            if seg.is_empty() {
                                return;
                            }
                            cur_plain.push_str(seg);
                            let esc = escape_typst_markup(seg);
                            match (em, strong) {
                                (true, true) => {
                                    cur_markup.push_str("#strong[#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push_str("]]");
                                }
                                (true, false) => {
                                    cur_markup.push_str("#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, true) => {
                                    cur_markup.push_str("#strong[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, false) => cur_markup.push_str(&esc),
                            }
                            seg.clear();
                        };

                    for ch in chars {
                        if ch.is_whitespace() {
                            push_seg(&mut seg, cur_plain, cur_markup);
                            flush(cur_plain, cur_markup, tokens);
                        } else {
                            seg.push(ch);
                        }
                    }
                    push_seg(&mut seg, cur_plain, cur_markup);
                }
                Inline::Superscript(s) => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#super[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Subscript(s) => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(s);
                    cur_markup.push_str("#sub[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Ruby { base, annotation } => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    cur_plain.push_str(base);
                    cur_markup.push_str("#quire-ruby[");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(base));
                    cur_markup.push_str("][");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(annotation));
                    cur_markup.push(']');
                }
                Inline::Footnote(children) => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    let mut fn_buf = String::new();
                    emit_inlines(&mut fn_buf, children);
                    cur_markup.push_str("#footnote[");
                    cur_markup.push_str(&fn_buf);
                    cur_markup.push(']');
                }
                Inline::Emphasis(children) => {
                    walk(
                        children, true, strong, initial, aborted, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::Strong(children) => {
                    walk(
                        children, em, true, initial, aborted, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::LineBreak => {
                    if initial.is_none() {
                        *aborted = true;
                        return;
                    }
                    flush(cur_plain, cur_markup, tokens);
                }
            }
        }
    }

    walk(
        inlines,
        false,
        false,
        &mut initial,
        &mut aborted,
        &mut cur_plain,
        &mut cur_markup,
        &mut tokens,
    );
    if aborted {
        return None;
    }
    flush(&mut cur_plain, &mut cur_markup, &mut tokens);
    initial.map(|ch| (ch, tokens))
}

fn typst_align_keyword(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn emit_heading(
    out: &mut String,
    level: u8,
    content: &[Inline],
    align: Option<TextAlign>,
    chapter_level: usize,
) {
    let sub_lvl = (chapter_level + usize::from(level.saturating_sub(1).max(1))).min(5);
    let mut h_rendered = String::new();
    emit_inlines(&mut h_rendered, content);
    if let Some(a) = align {
        let kw = typst_align_keyword(a);
        let _ = writeln!(
            out,
            "#[#set align({kw})\n#heading(level: {sub_lvl}, outlined: false)[{h_rendered}]]\n"
        );
    } else {
        let _ = writeln!(
            out,
            "#heading(level: {sub_lvl}, outlined: false)[{h_rendered}]\n"
        );
    }
}

fn emit_paragraph(
    out: &mut String,
    inlines: &[Inline],
    align: Option<TextAlign>,
    suppress_indent: bool,
) {
    let mut rendered = String::new();
    emit_inlines(&mut rendered, inlines);
    if let Some(a) = align {
        let kw = typst_align_keyword(a);
        let _ = writeln!(
            out,
            "#[#set align({kw})\n#par(justify: false, first-line-indent: 0pt)[{rendered}]]\n"
        );
    } else if suppress_indent {
        let _ = writeln!(out, "#par(first-line-indent: 0pt)[{rendered}]\n");
    } else {
        out.push_str(&rendered);
        out.push_str("\n\n");
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_image_block(
    out: &mut String,
    asset_id: &AssetId,
    alt: &str,
    caption: Option<Caption<'_>>,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) {
    if spec.placement == ImagePlacement::Hidden {
        return;
    }
    // Keep-with-next only means something for an image in the text flow: a full-page plate
    // sits between its own page breaks.
    let sticky = sticky && spec.placement == ImagePlacement::Inline;
    let body_w_mm =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(20.0);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(20.0);

    // Captions print as plain italic text, without Typst injecting a "Figure N:" prefix.
    let caption_plain: Option<String> = caption
        .map(|c| c.plain_text())
        .filter(|c| !c.trim().is_empty());
    let caption_markup: Option<String> = if caption_plain.is_some() {
        match caption {
            Some(Caption::Text(c)) => Some(escape_typst_markup(c)),
            Some(Caption::Paired(inlines)) => {
                let mut buf = String::new();
                emit_inlines(&mut buf, inlines);
                Some(buf)
            }
            None => None,
        }
    } else {
        None
    };

    if let Some(pa) = prepared_assets.get(asset_id) {
        match spec.placement {
            ImagePlacement::Inline => {
                let (target_w_mm, target_h_mm) = effective_inline_box_f64(
                    pa.aspect_dims(),
                    pa.width_px.zip(pa.height_px),
                    body_w_mm,
                    body_h_mm,
                    spec,
                    caption_markup.is_some(),
                );
                let align_str = match spec.alignment {
                    ImageAlignment::Left => "left",
                    ImageAlignment::Center => "center",
                    ImageAlignment::Right => "right",
                };
                let is_framed =
                    spec.rotation != ImageRotation::Deg0 || (spec.zoom - 1.0).abs() > 1e-4;
                let img_markup = if is_framed
                    && let Some((src_w, src_h)) = pa.aspect_dims()
                    && let Some(h_mm) = target_h_mm
                {
                    let geom = compute_framed_geometry(
                        src_w,
                        src_h,
                        target_w_mm,
                        h_mm,
                        PageArtworkFit::Contain,
                        spec.rotation,
                        spec.zoom,
                        1.0,
                        spec.offset_x,
                        spec.offset_y,
                    );
                    format_framed_image_box(&pa.vpath, geom)
                } else {
                    let h_expr = target_h_mm
                        .map(|h| format!("{h:.2}mm"))
                        .unwrap_or_else(|| "auto".to_string());
                    let inner = format!(
                        "#image(\"{}\", width: {:.2}mm, height: {h_expr}, fit: \"contain\")",
                        escape_typst_string(&pa.vpath),
                        target_w_mm
                    );
                    let rotated = match spec.rotation.degrees() {
                        0 => inner,
                        deg => format!("#rotate({deg}deg, reflow: true)[{inner}]"),
                    };
                    format!("#box(height: auto)[{rotated}]")
                };

                if spec.alignment == ImageAlignment::Center {
                    let _ = writeln!(
                        out,
                        "#block(breakable: false, sticky: {sticky}, width: 100%, above: 3mm, below: 3mm)[#align(center)[\n  {img_markup}",
                    );
                    if let Some(cap) = caption_markup {
                        let _ = writeln!(
                            out,
                            "  #v(1.8mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{cap}]"
                        );
                    }
                    out.push_str("]]\n\n");
                } else {
                    let _ = writeln!(
                        out,
                        "#block(breakable: false, sticky: {sticky}, width: 100%, above: 3mm, below: 3mm)[#align({align_str})[#box(width: {target_w_mm:.2}mm)[#align(center)[\n  {img_markup}",
                    );
                    if let Some(cap) = caption_markup {
                        let _ = writeln!(
                            out,
                            "  #v(1.8mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{cap}]"
                        );
                    }
                    out.push_str("]]]]\n\n");
                }
            }
            ImagePlacement::FullPagePlate => {
                out.push_str("#pagebreak(weak: true)\n");
                out.push_str("#metadata(true) <quire-plate>\n");
                let ((frame_w, frame_h), _) =
                    plate_frame_mm_with_caption(layout, spec.plate_fit, caption_plain.as_deref());
                let framed = if let Some((src_w, src_h)) = pa.aspect_dims() {
                    let geom = compute_framed_geometry(
                        src_w,
                        src_h,
                        frame_w,
                        frame_h,
                        spec.plate_fit,
                        spec.rotation,
                        spec.zoom,
                        1.0,
                        spec.offset_x,
                        spec.offset_y,
                    );
                    format_framed_image_box(&pa.vpath, geom)
                } else {
                    let fit_str = match spec.plate_fit {
                        PageArtworkFit::Cover => "cover",
                        PageArtworkFit::Contain | PageArtworkFit::Margins => "contain",
                    };
                    let inner = format!(
                        "#image(\"{}\", width: 100%, height: 100%, fit: \"{fit_str}\")",
                        escape_typst_string(&pa.vpath),
                    );
                    let rotated = match spec.rotation.degrees() {
                        0 => inner,
                        deg => format!("#rotate({deg}deg, reflow: true)[{inner}]"),
                    };
                    format!(
                        "#box(width: {frame_w:.3}mm, height: {frame_h:.3}mm, clip: true)[#align(center + horizon)[{rotated}]]"
                    )
                };

                if spec.plate_fit == PageArtworkFit::Margins {
                    let cap_snippet = caption_markup
                        .map(|c| {
                            format!(
                                "\n  #v(2.5mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{c}]"
                            )
                        })
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "#align(center + horizon)[#block(breakable: false)[{framed}{cap_snippet}]]\n#pagebreak(weak: true)\n",
                    );
                } else if let Some(cap) = caption_markup {
                    let caption_dy_mm = frame_h - layout.margin_top_mm + 2.5;
                    let _ = writeln!(
                        out,
                        "#quire-full-page-art([{framed}], bleed: true, extra: place(top + left, dy: {caption_dy_mm:.3}mm)[#block(width: {body_w_mm:.3}mm, breakable: false)[#align(center)[#set par(first-line-indent: 0pt, justify: false)\n#text(size: 8.5pt, style: \"italic\")[{cap}]]]])\n#pagebreak(weak: true)\n",
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "#quire-full-page-art([{framed}], bleed: true)\n#pagebreak(weak: true)\n",
                    );
                }
            }
            ImagePlacement::Hidden => {}
        }
    } else {
        let label = if !alt.is_empty() {
            format!("[Unreadable or missing image: {} ({})]", asset_id.0, alt)
        } else {
            format!("[Unreadable or missing image: {}]", asset_id.0)
        };
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, above: 2.5mm, below: 2.5mm, inset: 2.5mm, stroke: 0.4pt + luma(160))[#align(center)[#text(size: 8.5pt, style: \"italic\")[{}]]]\n",
            escape_typst_markup(&label)
        );
    }
}

fn emit_block(
    out: &mut String,
    block: &Block,
    chapter_level: usize,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) {
    match block {
        Block::Paragraph {
            content: inlines,
            align,
        } => {
            emit_paragraph(out, inlines, *align, false);
        }
        Block::Heading {
            level,
            content,
            align,
        } => {
            emit_heading(out, *level, content, *align, chapter_level);
        }
        Block::SceneBreak => {
            emit_scene_break(out, layout, prepared_assets, false);
        }
        Block::BlockQuote(blocks) => {
            if layout.text_direction == TextDirection::Rtl {
                out.push_str("#pad(right: 8mm, left: 4mm)[\n");
            } else {
                out.push_str("#pad(left: 8mm, right: 4mm)[\n");
            }
            for b in blocks {
                emit_block(
                    out,
                    b,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                );
            }
            out.push_str("]\n\n");
        }
        Block::List { ordered, items } => {
            if !items.is_empty() {
                let fn_name = if *ordered { "enum" } else { "list" };
                let _ = writeln!(
                    out,
                    "#block(above: 2mm, below: 2mm)[#set par(first-line-indent: 0pt)\n#{fn_name}("
                );
                for item in items {
                    out.push_str("  [");
                    emit_inlines(out, item);
                    out.push_str("],\n");
                }
                out.push_str(")]\n\n");
            }
        }
        Block::Table { headers, rows } => {
            let cols = headers
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let _ = writeln!(
                out,
                "#block(breakable: true, above: 3mm, below: 3mm)[#set text(size: 8.8pt)\n#set par(first-line-indent: 0pt, justify: false)\n#table(columns: {cols}, stroke: (x: none, y: 0.35pt), inset: (x: 4pt, y: 3pt),"
            );
            if !headers.is_empty() {
                out.push_str("  table.header(");
                for ci in 0..cols {
                    out.push_str("[#strong[");
                    if let Some(cell) = headers.get(ci) {
                        emit_inlines(out, cell);
                    }
                    out.push_str("]], ");
                }
                out.push_str("),\n");
            }
            for row in rows {
                out.push_str("  ");
                for ci in 0..cols {
                    out.push('[');
                    if let Some(cell) = row.get(ci) {
                        emit_inlines(out, cell);
                    }
                    out.push_str("], ");
                }
                out.push('\n');
            }
            out.push_str(")]\n\n");
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
            let source = caption
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(Caption::Text);
            emit_image_block(
                out,
                asset_id,
                alt,
                spec.resolve_caption(source),
                &spec,
                layout,
                prepared_assets,
                false,
            );
        }
    }
}

fn emit_scene_break(
    out: &mut String,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) {
    // Lock scene-break vertical rhythm to an exact multiple of `leading_pt` so
    // body lines following the break stay aligned to the facing page's baseline grid.
    let lead = layout.leading_pt.max(4.0);
    let gap = (layout.leading_pt - layout.font_size_pt).max(0.0);
    let pad = lead + gap;
    if let Some(orn_id) = &layout.scene_break_asset
        && let Some(pa) = prepared_assets.get(orn_id)
    {
        let height_pt = layout.scene_break_height_mm.clamp(4.0, 35.0) * (72.0 / 25.4);
        let slot_h = (height_pt / lead).ceil().max(1.0) * lead;
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {slot_h:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#align(center + horizon)[#image(\"{}\", width: 100%, height: {height_pt:.2}pt, fit: \"contain\")]]\n",
            escape_typst_string(&pa.vpath),
        );
    } else {
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {lead:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#set par(first-line-indent: 0pt, justify: false)\n#align(center + horizon)[{}]]\n",
            escape_typst_markup(&layout.scene_break_glyph)
        );
    }
}

/// Collapsible prose whitespace (ASCII space/tab/newlines/VT/FF and Unicode line/paragraph
/// separators). Intentional typographic spaces such as NBSP (`\u{00A0}`), NNBSP (`\u{202F}`),
/// em/en/thin spaces, and CJK ideographic space (`\u{3000}`) are preserved verbatim.
fn is_collapsible_ws(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WsState {
    /// Start of block/container or immediately after `#linebreak()`: drop collapsible whitespace.
    AtStart,
    /// Immediately after visible content: collapsible whitespace transitions to `PendingSpace`.
    AfterContent,
    /// Collapsible whitespace seen after content; flush one `' '` before the next visible non-break
    /// item, or drop if the container ends or `#linebreak()` occurs.
    PendingSpace,
    /// One `' '` was just flushed right before opening an inline wrapper (`#emph[`/`#strong[`):
    /// any leading collapsible whitespace inside the wrapper is dropped so spaces never double.
    JustEmittedSpace,
}

struct InlineEmitState {
    run_len: usize,
    ws: WsState,
}

impl InlineEmitState {
    fn new() -> Self {
        Self {
            run_len: 0,
            ws: WsState::AtStart,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineLeadKind {
    Empty,
    WhitespaceOnly,
    LineBreak,
    Visible,
}

fn classify_inlines_lead(inlines: &[Inline]) -> InlineLeadKind {
    let mut saw_ws = false;
    for inline in inlines {
        let kind = match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                if s.chars().any(|c| !is_collapsible_ws(c)) {
                    InlineLeadKind::Visible
                } else if !s.is_empty() {
                    InlineLeadKind::WhitespaceOnly
                } else {
                    InlineLeadKind::Empty
                }
            }
            Inline::Ruby { .. } | Inline::Footnote(_) => InlineLeadKind::Visible,
            Inline::LineBreak => InlineLeadKind::LineBreak,
            Inline::Emphasis(children) | Inline::Strong(children) => {
                classify_inlines_lead(children)
            }
        };
        match kind {
            InlineLeadKind::Empty => {}
            InlineLeadKind::WhitespaceOnly => saw_ws = true,
            InlineLeadKind::LineBreak => return InlineLeadKind::LineBreak,
            InlineLeadKind::Visible => return InlineLeadKind::Visible,
        }
    }
    if saw_ws {
        InlineLeadKind::WhitespaceOnly
    } else {
        InlineLeadKind::Empty
    }
}

fn emit_inlines(out: &mut String, inlines: &[Inline]) {
    let mut state = InlineEmitState::new();
    emit_inlines_with_state(out, inlines, &mut state);
}

/// Emits Typst inline markup using string literals (`#"..."`) while normalizing collapsible
/// whitespace across inline boundaries and inserting `\u{200B}` soft break opportunities inside
/// overly-long whitespace-free runs (e.g. URLs or adjacent unspaced `<em>` tokens).
fn emit_inlines_with_state(out: &mut String, inlines: &[Inline], state: &mut InlineEmitState) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => emit_typst_string_literal(out, s, state, true),
            Inline::Emphasis(children) => match classify_inlines_lead(children) {
                InlineLeadKind::Empty => {}
                InlineLeadKind::WhitespaceOnly => {
                    if state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.run_len = 0;
                    }
                }
                InlineLeadKind::LineBreak => {
                    out.push_str("#emph[");
                    emit_inlines_with_state(out, children, state);
                    out.push(']');
                }
                InlineLeadKind::Visible => {
                    if state.ws == WsState::PendingSpace {
                        out.push(' ');
                        state.ws = WsState::JustEmittedSpace;
                        state.run_len = 0;
                    } else if state.run_len >= 16 {
                        out.push('\u{200B}');
                        state.run_len = 0;
                    }
                    out.push_str("#emph[");
                    emit_inlines_with_state(out, children, state);
                    out.push(']');
                }
            },
            Inline::Strong(children) => match classify_inlines_lead(children) {
                InlineLeadKind::Empty => {}
                InlineLeadKind::WhitespaceOnly => {
                    if state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.run_len = 0;
                    }
                }
                InlineLeadKind::LineBreak => {
                    out.push_str("#strong[");
                    emit_inlines_with_state(out, children, state);
                    out.push(']');
                }
                InlineLeadKind::Visible => {
                    if state.ws == WsState::PendingSpace {
                        out.push(' ');
                        state.ws = WsState::JustEmittedSpace;
                        state.run_len = 0;
                    } else if state.run_len >= 16 {
                        out.push('\u{200B}');
                        state.run_len = 0;
                    }
                    out.push_str("#strong[");
                    emit_inlines_with_state(out, children, state);
                    out.push(']');
                }
            },
            Inline::Superscript(s) => {
                if !s.chars().any(|c| !is_collapsible_ws(c)) {
                    if !s.is_empty() && state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.run_len = 0;
                    }
                    continue;
                }
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                    state.ws = WsState::JustEmittedSpace;
                    state.run_len = 0;
                }
                out.push_str("#super[");
                emit_typst_string_literal(out, s, state, true);
                out.push(']');
            }
            Inline::Subscript(s) => {
                if !s.chars().any(|c| !is_collapsible_ws(c)) {
                    if !s.is_empty() && state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.run_len = 0;
                    }
                    continue;
                }
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                    state.ws = WsState::JustEmittedSpace;
                    state.run_len = 0;
                }
                out.push_str("#sub[");
                emit_typst_string_literal(out, s, state, true);
                out.push(']');
            }
            Inline::Ruby { base, annotation } => {
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                }
                out.push_str("#quire-ruby[");
                out.push_str(&escape_typst_markup_no_wrap(base));
                out.push_str("][");
                out.push_str(&escape_typst_markup_no_wrap(annotation));
                out.push(']');
                state.ws = WsState::AfterContent;
                state.run_len = 0;
            }
            Inline::Footnote(children) => {
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                }
                out.push_str("#footnote[");
                let mut fn_state = InlineEmitState::new();
                emit_inlines_with_state(out, children, &mut fn_state);
                out.push(']');
                state.ws = WsState::AfterContent;
                state.run_len = 0;
            }
            Inline::LineBreak => {
                out.push_str("#linebreak()");
                state.ws = WsState::AtStart;
                state.run_len = 0;
            }
        }
    }
}

/// Returns `true` for scripts with native UAX#14 or dictionary line-breaking in Typst
/// (CJK ideographs/kana, Thai, Lao, Khmer, Myanmar) where injecting `\u{200B}` would
/// disrupt kinsoku rules or split words mid-syllable.
fn is_script_self_breaking(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x2E80..=0x9FFF // CJK Radicals, Symbols, Hiragana, Katakana, Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFE30..=0xFE4F // CJK Compatibility Forms
            | 0xFF00..=0xFFEF // Fullwidth & Halfwidth Forms
            | 0x20000..=0x2FA1F // CJK Extensions
    )
}

/// Emits `s` as a Typst string literal (`#"..."`) in content mode while collapsing ASCII/line-break
/// whitespace runs (matching Typst's markup-mode whitespace behavior without invoking markup-mode
/// syntax parsing for numbered lists, headings, or smart quotes).
fn emit_typst_string_literal(
    out: &mut String,
    s: &str,
    state: &mut InlineEmitState,
    soft_wrap: bool,
) {
    let mut literal = String::new();
    let mut leading_space = false;

    for ch in s.chars() {
        if is_collapsible_ws(ch) {
            state.run_len = 0;
            if state.ws == WsState::AfterContent {
                state.ws = WsState::PendingSpace;
            }
            continue;
        }

        if state.ws == WsState::PendingSpace {
            if literal.is_empty() {
                leading_space = true;
            } else {
                literal.push(' ');
            }
            state.run_len = 0;
        }
        state.ws = WsState::AfterContent;

        match ch {
            '\\' => literal.push_str("\\\\"),
            '"' => literal.push_str("\\\""),
            _ => literal.push(ch),
        }

        if soft_wrap {
            if ch.is_whitespace() || is_script_self_breaking(ch) {
                state.run_len = 0;
                continue;
            }
            state.run_len += 1;
            let is_break_punct = matches!(
                ch,
                '/' | '-' | '_' | '.' | ',' | ';' | ':' | '?' | '&' | '=' | ']' | ')' | '—' | '…'
            );
            if (state.run_len >= 24 && is_break_punct) || state.run_len >= 36 {
                literal.push('\u{200B}');
                state.run_len = 0;
            }
        }
    }

    if !literal.is_empty() {
        if leading_space {
            out.push(' ');
        }
        out.push_str("#\"");
        out.push_str(&literal);
        out.push_str("\";");
    }
}

/// Emits `s` as a Typst string literal (`#"..."`) in content mode without soft-wrap breaks.
fn escape_typst_markup_no_wrap(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 6);
    let mut state = InlineEmitState::new();
    emit_typst_string_literal(&mut out, s, &mut state, false);
    out
}

pub(super) fn escape_typst_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut state = InlineEmitState::new();
    emit_typst_string_literal(&mut out, s, &mut state, true);
    out
}

pub(super) fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}
