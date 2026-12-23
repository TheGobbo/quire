//! The text of a node in its section, with the full-page plates among it.

use super::super::{
    BlockFlow, DocxBuildCtx, Drawing, ExportBlock, FigureLook, MM_TO_EMU, MM_TO_TWIPS, PageSetup,
};
use super::sections::BodySections;
use super::{Edition, Titled};
use crate::error::SessionError;
use crate::export::inlines_plain_text;
use crate::images::{
    FramedImageGeometry, body_height_mm, body_width_mm, compute_framed_geometry,
    plate_frame_mm_with_caption, printable_asset,
};
use crate::model::{
    AssetId, ImagePlacement, ImageSpec, LayoutSpec, MM_TO_PT, PageArtworkFit, has_visible_text,
};

/// The gap print leaves between a plate and its caption.
const PLATE_CAPTION_GAP_MM: f64 = 2.5;
/// The most of the width of a page of vertical text that the caption of a plate gets. Print gives it
/// this much of the height.
const MAX_CAPTION_SHARE: f64 = 0.55;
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

/// The frame of a plate on `page`, in mm. The page of print can be larger than Word allows and have
/// smaller margins than the file. What the page of the file lacks comes off the frame, not off the
/// room for the caption.
fn plate_frame_mm(
    layout: &LayoutSpec,
    fit: PageArtworkFit,
    caption: Option<&str>,
    page: &PageSetup,
) -> (f64, f64) {
    let ((mut width, mut height), _) = plate_frame_mm_with_caption(layout, fit, caption);
    let (print, file) = if fit == PageArtworkFit::Margins {
        let print = (body_width_mm(layout), body_height_mm(layout));
        (print, (page.text_width(), page.text_height()))
    } else {
        let print = (layout.trim_width_mm, layout.trim_height_mm);
        (print, (page.width, page.height))
    };
    if page.is_vertical_rl && caption.is_some() {
        // The caption is the next line, so its room is at the left of the picture, not under it.
        width -= (print.1 - height).clamp(0.0, width * MAX_CAPTION_SHARE);
        height = print.1;
    }
    let mm = |twips: u32| f64::from(twips) / MM_TO_TWIPS;
    let (file_w, file_h) = (mm(file.0), mm(file.1));
    let slack = caption.map_or(PLATE_SLACK_MM, |_| PLATE_SLACK_MM.max(PLATE_CAPTION_GAP_MM));
    let beside = if page.is_vertical_rl { slack } else { 0.0 };
    (
        (width - (print.0 - file_w).max(0.0)).min(file_w - beside),
        (height - (print.1 - file_h).max(0.0)).min(file_h - slack),
    )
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
            "{}<w:spacing w:before=\"{}\" w:after=\"{}\"/>\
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
                    let paired = match next {
                        Some(ExportBlock::Paragraph { content, .. }) if *caption_follows => {
                            Some(inlines_plain_text(content))
                        }
                        _ => None,
                    };
                    return self.plate(&plate, alt, caption.as_deref(), paired.as_deref());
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
    /// it, and `paired` is a paragraph that comes next.
    fn plate(
        &mut self,
        plate: &Plate<'_>,
        alt: &str,
        caption: Option<&str>,
        paired: Option<&str>,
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
        let has_caption = caption.or(paired).is_some();
        let frame = plate_frame_mm(layout, spec.plate_fit, caption.or(paired), &page);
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
