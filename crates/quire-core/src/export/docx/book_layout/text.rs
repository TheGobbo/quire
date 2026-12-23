//! The text of a node in its section, with the full-page plates among it.

use super::super::{
    BlockFlow, DocxBuildCtx, Drawing, ExportBlock, FigureLook, MM_TO_EMU, MM_TO_TWIPS, PageSetup,
    ParagraphLook, TWIPS_PER_PT,
};
use super::sections::BodySections;
use super::{Edition, Titled};
use crate::error::SessionError;
use crate::export::inlines_plain_text;
use crate::images::{
    FramedImageGeometry, compute_framed_geometry, plate_frame_mm_with_caption, printable_asset,
};
use crate::model::{
    AssetId, ImagePlacement, ImageSpec, Inline, LayoutSpec, MM_TO_PT, PageArtworkFit,
    has_visible_text, plain_lines,
};

/// The gap print leaves between a plate and its caption.
const PLATE_CAPTION_GAP_MM: f64 = 2.5;
/// The least depth of a plate that shares its page with its caption.
const MIN_PLATE_MM: f64 = 4.0;
/// The depth of a plate whose page has no room for its caption too, as a share of the page.
const CROWDED_PLATE_SHARE: f64 = 0.5;
/// How much room a font takes, as shares of its size. Word may have to set a caption in another font
/// than the book, so what it needs is only known to lie between two.
struct FontRoom {
    line: f64,
    capital: f64,
    letter: f64,
}
const LARGE_FONT: FontRoom = FontRoom {
    line: 1.4,
    capital: 0.75,
    letter: 0.55,
};
const SMALL_FONT: FontRoom = FontRoom {
    line: 1.05,
    capital: 0.55,
    letter: 0.4,
};
/// What a plate that fills its page leaves free of it: the empty lines of the header and the footer,
/// and what the line that holds the picture is taller than the picture.
const PLATE_SLACK_MM: f64 = 4.0 / MM_TO_PT;
/// EMU in a twip.
const TWIP_TO_EMU: i64 = 635;
/// The run formatting of a plate, whose line is then hardly taller than the picture.
const PLATE_R_PR: &str = "<w:rPr><w:sz w:val=\"2\"/><w:szCs w:val=\"2\"/></w:rPr>";

/// A picture that print sets on a page of its own.
struct Plate<'a> {
    spec: &'a ImageSpec,
    /// Its place in `DocxBuildCtx::media`.
    media: usize,
    aspect: (f64, f64),
}

/// The part of a picture that shows in its frame, in mm from the top left of the frame.
struct Shown {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    /// `Drawing::crop`.
    crop: [f64; 4],
}

impl Shown {
    fn in_frame(geometry: &FramedImageGeometry) -> Self {
        let g = geometry;
        let (x, y) = (g.dx_mm.max(0.0), g.dy_mm.max(0.0));
        let right = (g.dx_mm + g.vis_w_mm).min(g.frame_w_mm);
        let bottom = (g.dy_mm + g.vis_h_mm).min(g.frame_h_mm);
        // Cut from the left, top, right and bottom as the picture lies on the page.
        let mut crop = [
            (x - g.dx_mm) / g.vis_w_mm,
            (y - g.dy_mm) / g.vis_h_mm,
            (g.dx_mm + g.vis_w_mm - right) / g.vis_w_mm,
            (g.dy_mm + g.vis_h_mm - bottom) / g.vis_h_mm,
        ];
        // The crop comes before the turn. A quarter turn clockwise brings the left edge to the top.
        crop.rotate_left(usize::from(g.rotation.degrees() / 90));
        Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
            crop,
        }
    }

    /// The space before and after the line of the picture, and how far the middle of the picture is
    /// from the middle of that line, in a frame of this size.
    fn place(&self, frame: (f64, f64), is_vertical_rl: bool) -> (f64, f64, f64) {
        let left = frame.0 - self.x - self.width;
        let below = frame.1 - self.y - self.height;
        if is_vertical_rl {
            // Lines run down the page and follow each other from the right.
            (left, self.x, (self.y - below) / 2.0)
        } else {
            (self.y, below, (self.x - left) / 2.0)
        }
    }

    /// The width and the height that `place` leaves in a frame of this size: along the line as far
    /// as a picture can reach around the same middle, and across it to the edge of the frame. A
    /// caption keeps its place, so the picture above it is no taller.
    fn room(&self, frame: (f64, f64), is_vertical_rl: bool, has_caption: bool) -> (f64, f64) {
        let along = |start: f64, length: f64, line: f64| line - (2.0 * start + length - line).abs();
        if is_vertical_rl {
            let width = if has_caption { 0.0 } else { self.x } + self.width;
            (width, along(self.y, self.height, frame.1))
        } else {
            let height = if has_caption {
                self.height
            } else {
                frame.1 - self.y
            };
            (along(self.x, self.width, frame.0), height)
        }
    }
}

/// The paragraph that follows a plate on its page, by what Word sets it in.
struct PlateCaption {
    /// The words as print measures them, which takes a line break of a paragraph for a space.
    text: String,
    /// The words between the breaks that the file has. Word can break these lines further.
    lines: Vec<String>,
    look: ParagraphLook,
}

impl PlateCaption {
    /// A caption that the picture has.
    fn of_picture(text: &str) -> Self {
        Self {
            text: text.to_string(),
            lines: text.trim().split('\n').map(str::to_string).collect(),
            look: ParagraphLook::CAPTION,
        }
    }

    /// A paragraph of the text.
    fn of_text(content: &[Inline], layout: &LayoutSpec, in_quote: bool) -> Self {
        Self {
            text: inlines_plain_text(content),
            lines: plain_lines(content),
            look: if in_quote {
                ParagraphLook::quote(layout)
            } else {
                ParagraphLook::normal(layout)
            },
        }
    }

    /// The room that it takes in `font`, in mm, on a page with lines of this many twips.
    fn depth_mm(&self, line_length: u32, font: &FontRoom) -> f64 {
        let look = &self.look;
        let pt = |twips: u32| f64::from(twips) / TWIPS_PER_PT;
        let size = look.size_pt();
        let line = pt(line_length.saturating_sub(2 * look.indent));
        let first_line_em = pt(look.first_line) / size;
        let lines = self.line_count((line / size).max(1.0), first_line_em, font);
        let pitch = (size * font.line).max(pt(look.leading));
        (pt(look.before) + f64::from(lines) * pitch) / MM_TO_PT
    }

    /// How many lines of this length it takes in `font`, when the first one starts this much further.
    fn line_count(&self, line_em: f64, first_line_em: f64, font: &FontRoom) -> u32 {
        let letter_em = |c| match c {
            _ if fills_square(c) => 1.0,
            _ if c.is_uppercase() => font.capital,
            _ => font.letter,
        };
        let mut count = 0;
        let mut start = first_line_em;
        for line in &self.lines {
            count += 1;
            // A line after a break starts where those that Word breaks do.
            let mut used = std::mem::take(&mut start);
            for word in line.split_whitespace() {
                let mut space = if used > 0.0 { font.letter } else { 0.0 };
                // A line can end after any letter that fills a square.
                for part in word.split_inclusive(fills_square) {
                    let width: f64 = part.chars().map(letter_em).sum();
                    if used > 0.0 && used + space + width > line_em {
                        count += 1;
                        (used, space) = (0.0, 0.0);
                    }
                    used += std::mem::take(&mut space) + width;
                    // A word longer than a line goes on in the next ones.
                    while used > line_em {
                        count += 1;
                        used -= line_em;
                    }
                }
            }
        }
        count
    }
}

/// Whether a letter is as wide as it is high in every font, as those of the scripts of East Asia are,
/// which come from here on.
fn fills_square(c: char) -> bool {
    c >= '\u{2E80}'
}

/// The frame of a plate on `page`, in mm: that of print, as far as the page of the file has room for
/// it. `margin` is the one that a plate that bleeds leaves to its caption at the end of the page.
fn plate_frame_mm(
    layout: &LayoutSpec,
    fit: PageArtworkFit,
    caption: Option<&PlateCaption>,
    page: &PageSetup,
    margin: u32,
) -> (f64, f64) {
    let mm = |twips: u32| f64::from(twips) / MM_TO_TWIPS;
    let page_depth = mm(page.text_depth());
    let mut depth = page_depth - PLATE_SLACK_MM;
    if let Some(caption) = caption {
        let beside = |depth: f64, font: &FontRoom| {
            depth - PLATE_CAPTION_GAP_MM - caption.depth_mm(page.line_length(), font)
        };
        let least = beside(depth, &LARGE_FONT);
        depth = if least - mm(margin) >= MIN_PLATE_MM {
            least - mm(margin)
        } else if beside(page_depth, &SMALL_FONT) >= MIN_PLATE_MM {
            least.max(MIN_PLATE_MM)
        } else {
            // No font brings both on the page, so the caption goes on after it.
            page_depth * CROWDED_PLATE_SHARE
        };
    }
    // Print has the caption under the picture, also where the file has it at the left.
    let above = caption
        .filter(|_| !page.is_vertical_rl)
        .map(|caption| caption.text.as_str());
    let ((width, height), _) = plate_frame_mm_with_caption(layout, fit, above);
    let (file_w, file_h) = if fit == PageArtworkFit::Margins {
        (page.text_width(), page.text_height())
    } else {
        (page.width, page.height)
    };
    if page.is_vertical_rl {
        (width.min(depth), height.min(mm(file_h) - PLATE_SLACK_MM))
    } else {
        (width.min(mm(file_w)), height.min(depth))
    }
}

/// The space around the line of a plate, in twips. It is rounded down, so it never takes any of the
/// room of the picture.
struct PlateSpace {
    before: i64,
    after: i64,
    /// The indents at both ends of the line. A plate that bleeds reaches into the margins.
    start: i64,
    end: i64,
}

impl PlateSpace {
    fn new(before_mm: f64, after_mm: f64, shift_mm: f64, page: &PageSetup, bleeds: bool) -> Self {
        let twips = |mm: f64| (mm * MM_TO_TWIPS) as i64;
        // A centered line moves by half of what one end of it loses.
        let shift = twips(shift_mm * 2.0);
        let (start, end) = if bleeds { page.line_margins() } else { (0, 0) };
        Self {
            before: twips(before_mm).max(0),
            after: twips(after_mm).max(0),
            start: shift.max(0) - i64::from(start),
            end: (-shift).max(0) - i64::from(end),
        }
    }

    /// As children of `w:pPr`.
    fn p_pr(&self, has_caption: bool) -> String {
        format!(
            "{}<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"240\" w:lineRule=\"auto\"/>\
             <w:ind w:left=\"{}\" w:right=\"{}\" w:firstLine=\"0\"/>{PLATE_R_PR}",
            if has_caption { "<w:keepNext/>" } else { "" },
            self.before,
            self.after,
            self.start,
            self.end,
        )
    }

    /// The width and the height that it leaves on `page`, in EMU.
    fn room(&self, page: &PageSetup) -> (i64, i64) {
        let along = i64::from(page.line_length()) - self.start - self.end;
        let across = i64::from(page.text_depth()) - self.before - self.after;
        let (width, height) = if page.is_vertical_rl {
            (across, along)
        } else {
            (along, across)
        };
        (width * TWIP_TO_EMU, height * TWIP_TO_EMU)
    }
}

/// Writes the blocks of one node.
struct TextWriter<'w, 'a, 'e> {
    ctx: &'w mut DocxBuildCtx<'a>,
    sections: &'w mut BodySections,
    edition: &'w Edition<'e>,
    heading_level: usize,
    /// Whether the next paragraph is the caption of the plate just written.
    captions_plate: bool,
}

impl<'a> DocxBuildCtx<'a> {
    pub(super) fn emit_text(
        &mut self,
        title: &Titled<'_, 'a>,
        sections: &mut BodySections,
        edition: &Edition<'_>,
    ) -> Result<(), SessionError> {
        let kept = self.layout.keep_with_next_blocks.get(&title.node.node_id);
        let is_kept = |blocks: std::ops::Range<usize>| {
            kept.is_some_and(|kept| kept.range(blocks).next().is_some())
        };
        let mut writer = TextWriter {
            ctx: self,
            sections,
            edition,
            heading_level: title.depth + 1,
            captions_plate: false,
        };
        // Print starts these paragraphs flush: the first one, and any after a heading or a scene
        // break.
        let mut opens_text = true;
        // Whether the next paragraph, the caption of an image, stays with what follows it.
        let mut caption_stays: Option<bool> = None;
        for (i, (source, block)) in title.text.iter().enumerate() {
            let keep_next = match block {
                ExportBlock::Image {
                    asset_id,
                    caption_follows,
                    ..
                } => {
                    // Print keeps an image and its caption together, so a mark on either keeps
                    // both. A plate has its own page.
                    let held = source.start..source.end + usize::from(*caption_follows);
                    let stays = writer.ctx.plate(asset_id).is_none() && is_kept(held);
                    caption_stays = caption_follows.then_some(stays);
                    stays || *caption_follows
                }
                _ => caption_stays
                    .take()
                    .unwrap_or_else(|| is_kept(source.clone())),
            };
            let flow = BlockFlow {
                keep_next,
                no_indent: opens_text,
            };
            let next = title.text.get(i + 1).map(|(_, next)| next);
            writer.block(block, next, false, flow)?;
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

    /// The picture as a plate, when print sets it on a page of its own.
    fn plate(&self, asset: &AssetId) -> Option<Plate<'a>> {
        let project = self.project;
        let spec = project
            .image_overrides
            .get(asset)
            .filter(|spec| spec.placement == ImagePlacement::FullPagePlate)?;
        let (_, dims) = printable_asset(asset, &self.work.assets, &project.custom_assets).ok()?;
        Some(Plate {
            spec,
            media: *self.media_by_asset.get(asset)?,
            aspect: dims.aspect_dims(),
        })
    }
}

impl<'a> TextWriter<'_, 'a, '_> {
    /// Writes `block`, which `next` follows.
    fn block(
        &mut self,
        block: &ExportBlock<'a>,
        next: Option<&ExportBlock<'a>>,
        in_quote: bool,
        flow: BlockFlow,
    ) -> Result<(), SessionError> {
        match block {
            ExportBlock::BlockQuote(inner) => {
                for (i, child) in inner.iter().enumerate() {
                    let flow = BlockFlow {
                        keep_next: matches!(
                            child,
                            ExportBlock::Image {
                                caption_follows: true,
                                ..
                            }
                        ),
                        ..BlockFlow::default()
                    };
                    self.block(child, inner.get(i + 1), true, flow)?;
                }
                return Ok(());
            }
            ExportBlock::Image {
                asset_id,
                alt,
                caption,
                caption_follows,
            } => {
                if let Some(plate) = self.ctx.plate(asset_id) {
                    self.captions_plate = *caption_follows;
                    let below = match (caption, next) {
                        (Some(text), _) => Some(PlateCaption::of_picture(text)),
                        (None, Some(ExportBlock::Paragraph { content, .. }))
                            if *caption_follows =>
                        {
                            Some(PlateCaption::of_text(content, self.ctx.layout, in_quote))
                        }
                        _ => None,
                    };
                    return self.plate(&plate, alt, caption.as_deref(), below.as_ref());
                }
            }
            _ => {}
        }
        let from = self.ctx.body_xml.len();
        self.ctx
            .emit_block(block, self.heading_level, in_quote, flow)?;
        if !std::mem::take(&mut self.captions_plate) && self.ctx.body_xml.len() > from {
            self.sections
                .go_on_after_plate(self.ctx, from, self.edition)?;
        }
        Ok(())
    }

    /// Writes a plate on pages of its own, as print frames and turns it. `caption` is written with
    /// it, and `below` is the paragraph that comes next: that caption, or one of the text.
    fn plate(
        &mut self,
        plate: &Plate<'_>,
        alt: &str,
        caption: Option<&str>,
        below: Option<&PlateCaption>,
    ) -> Result<(), SessionError> {
        let layout = self.ctx.layout;
        let spec = plate.spec;
        let bleeds = spec.plate_fit != PageArtworkFit::Margins;
        self.sections.begin_plate(self.ctx, bleeds, self.edition)?;

        let page = if bleeds {
            self.edition.page.bleeding()
        } else {
            self.edition.page.clone()
        };
        let has_caption = below.is_some();
        let margin = match bleeds {
            true if page.is_vertical_rl => self.edition.page.left,
            true => self.edition.page.bottom,
            false => 0,
        };
        let frame = plate_frame_mm(layout, spec.plate_fit, below, &page, margin);
        let geometry = compute_framed_geometry(
            plate.aspect.0,
            plate.aspect.1,
            frame.0,
            frame.1,
            spec.plate_fit,
            spec.rotation,
            spec.zoom,
            1.0,
            spec.offset_x,
            spec.offset_y,
        );
        let shown = Shown::in_frame(&geometry);
        let (before, below, shift) = shown.place(frame, page.is_vertical_rl);
        let after = if has_caption {
            below + PLATE_CAPTION_GAP_MM
        } else {
            0.0
        };
        let space = PlateSpace::new(before, after, shift, &page, bleeds);
        let room = shown.room(frame, page.is_vertical_rl, has_caption);
        let on_page = space.room(&page);
        let (width, height) = spec.rotation.rotated_dims_f64(shown.width, shown.height);
        let emu = |mm: f64| (mm * MM_TO_EMU).round().max(1.0) as i64;
        let drawing = Drawing {
            media: plate.media,
            cx: emu(width),
            cy: emu(height),
            room: (
                ((room.0 * MM_TO_EMU) as i64).min(on_page.0),
                ((room.1 * MM_TO_EMU) as i64).min(on_page.1),
            ),
            alt,
            opacity: None,
            rotation: spec.rotation,
            crop: shown.crop,
        };
        let look = FigureLook {
            figure_p_pr: &space.p_pr(has_caption),
            figure_r_pr: PLATE_R_PR,
            caption_p_pr: "",
        };
        self.ctx.emit_figure(&drawing, caption, &look)
    }
}
