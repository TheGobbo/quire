//! Book-subset semantic OOXML `.docx` exporter.
//!
//! Produces a clean `.docx` targeting Microsoft Word, Google Docs, LibreOffice Writer, Apple Pages,
//! Affinity Publisher, and lossless Quire round-trip via `Quire*` local-evidence styles and direct
//! `<w:outlineLvl>` depth markers. The file is a clean manuscript unless the caller asks for
//! [`book_layout`], which lays the same manuscript out as the printed book.

mod book_layout;
pub mod style_names;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Cursor;

use image::{ImageFormat, ImageReader, Rgba, RgbaImage};

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::{ErrorReason, SessionError};
use crate::images::{ImageIntrinsicDims, MAX_IMAGE_PIXELS, fit_contain_f64};
use crate::model::bounds::BOUNDS;
use crate::model::{
    Asset, AssetId, ImageRotation, Inline, LayoutSpec, NodeKind, OrderedListStyle, PageDirection,
    Project, SourceWritingMode, TextAlign, Work,
};
use crate::policy::MAX_DOCX_RELATIONSHIPS;

use super::{
    BoundedZipWriter, ExportBinding, ExportBlock, ExportManuscriptArgs, ExportManuscriptFormat,
    ExportNode, ManuscriptExportResult, canonical_export_image_mime_ext, charge_export_bytes,
    escape_xml_attr, escape_xml_text, export_binding, is_already_compressed_mime,
    is_export_horizontal_rtl, list_item_starts_with_literal_bullet, push_xml_text,
    reads_back_as_scene_break, resolve_export_blocks, resolve_export_selection,
    resolve_modified_utc,
};
use book_layout::{BookStyles, MarginPart};

const MM_TO_TWIPS: f64 = 56.6929133858;
const MM_TO_EMU: f64 = 36_000.0;
const TWIPS_PER_PT: f64 = 20.0;
const DRAWING_PICTURE_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const DRAWING_GROUP_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const MAX_DOCX_PAGE_TWIPS: u32 = 31_680; // Word OOXML schema maximum (22 in)
/// Longest font name Word accepts in `w:rFonts` (MS-OI29500 2.1.88: fewer than 32 characters). A
/// book can hold a longer one.
const MAX_DOCX_FONT_NAME_CHARS: usize = 31;

const REL_TYPE_OFFICE_DOC: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_TYPE_CORE_PROPS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
const REL_TYPE_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const REL_TYPE_NUMBERING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const REL_TYPE_FOOTNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
const REL_TYPE_SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
const REL_TYPE_IMAGE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

struct DocxMediaEntry<'a> {
    rel_id: String,
    filename: String,
    ext: &'static str,
    mime: &'static str,
    bytes: Cow<'a, [u8]>,
    width_emu: i64,
    height_emu: i64,
    is_svg: bool,
}

/// How a book layout sets one block. The default leaves it all to the block's style.
#[derive(Clone, Copy, Default)]
struct BlockFlow {
    /// Stay on the page of the next paragraph.
    keep_next: bool,
    /// Start flush, as the first paragraph of a chapter does.
    no_indent: bool,
}

impl BlockFlow {
    fn keep_next_xml(self) -> &'static str {
        if self.keep_next { "<w:keepNext/>" } else { "" }
    }
}

/// A picture of the file as one drawing shows it.
#[derive(Clone, Copy)]
struct Drawing<'s> {
    /// Its place in `DocxBuildCtx::media`.
    media: usize,
    /// The size of the part it shows, before it turns, in EMU.
    cx: i64,
    cy: i64,
    /// The width and the height that its line and its page have for it, in EMU.
    room: (i64, i64),
    alt: &'s str,
    /// The strength it is faded to.
    opacity: Option<f64>,
    rotation: ImageRotation,
    /// What it cuts from the left, top, right and bottom of the picture, as shares of its size
    /// before it turns.
    crop: [f64; 4],
}

impl Drawing<'_> {
    /// The turn, in the attribute of `a:xfrm`.
    fn turn_xml(&self) -> String {
        match self.rotation.degrees() {
            0 => String::new(),
            degrees => format!(" rot=\"{}\"", u32::from(degrees) * 60_000),
        }
    }

    /// `wp:extent` has the size before the turn. A picture that lies on its side takes this much
    /// more above and below, or at its sides.
    fn turned_overhang_xml(&self) -> String {
        if !self.rotation.swaps_dimensions() {
            return String::new();
        }
        let beside = ((self.cy - self.cx) / 2).max(0);
        let above = ((self.cx - self.cy) / 2).max(0);
        format!("<wp:effectExtent l=\"{beside}\" t=\"{above}\" r=\"{beside}\" b=\"{above}\"/>")
    }

    /// The picture for a reader that knows no groups. On its side it takes up a square as long as
    /// the picture, so it is smaller where the page has no room for that.
    fn alone(self) -> Self {
        if !self.rotation.swaps_dimensions() {
            return self;
        }
        let longest = self.cx.max(self.cy);
        let side = longest.min(self.room.0).min(self.room.1);
        let scaled = |length: i64| (length * side / longest).max(1);
        Self {
            cx: scaled(self.cx),
            cy: scaled(self.cy),
            ..self
        }
    }

    fn crop_xml(&self) -> String {
        let [left, top, right, bottom] = self.crop;
        let (left, right) = opposite_cuts(left, right);
        let (top, bottom) = opposite_cuts(top, bottom);
        if left + top + right + bottom == 0 {
            return String::new();
        }
        format!("<a:srcRect l=\"{left}\" t=\"{top}\" r=\"{right}\" b=\"{bottom}\"/>")
    }
}

/// What a crop cuts from two opposite edges, in thousandths of a percent of the length between
/// them. At least one of these is left, since a picture with nothing left has no size to show.
fn opposite_cuts(first: f64, second: f64) -> (u32, u32) {
    const MOST: u32 = 99_999;
    let units = |share: f64| (share * 100_000.0).round().max(0.0) as u32;
    let first = units(first).min(MOST);
    (first, units(second).min(MOST - first))
}

/// What a `wp:inline` holds.
struct InlineShape {
    /// The room it takes in its line, in EMU.
    size: (i64, i64),
    /// `wp:effectExtent`, for a shape that reaches out of that room.
    overhang: String,
    /// The namespace of the shape, which names its kind.
    uri: &'static str,
    shape: String,
}

/// What a figure sets apart from its styles, as children of `w:pPr` and a `w:rPr`.
#[derive(Default)]
struct FigureLook<'s> {
    figure_p_pr: &'s str,
    figure_r_pr: &'s str,
    caption_p_pr: &'s str,
}

struct DocxBuildCtx<'a> {
    work: &'a Work,
    project: &'a Project,
    layout: &'a LayoutSpec,
    book_layout: bool,
    include_hidden_images: bool,
    is_rtl: bool,
    ruby_lid: String,
    body_w_mm: f64,
    body_h_mm: f64,
    body_xml: String,
    footnotes: Vec<&'a [Inline]>,
    media: Vec<DocxMediaEntry<'a>>,
    media_by_asset: HashMap<AssetId, usize>,
    total_bytes_budget: usize,
    max_total_bytes: usize,
    svg_placeholder_rel_id: Option<String>,
    svg_placeholder_bytes: Option<Vec<u8>>,
    next_rel_num: usize,
    next_docpr_id: usize,
    hidden_images_omitted: usize,
    webp_transcoded_count: usize,
    svg_compat_count: usize,
    omitted_images: Vec<StructuredWarning>,
    warned_omitted_assets: HashSet<AssetId>,
    /// Pictures of the layout already reported as unreadable. The manuscript can hold the same
    /// picture, which has a policy of its own.
    unreadable_layout_assets: HashSet<AssetId>,
    ordered_list_nums: Vec<(u32, OrderedListStyle, u32)>,
}

impl<'a> DocxBuildCtx<'a> {
    fn alloc_rel_id(&mut self) -> String {
        let id = format!("rId{}", self.next_rel_num);
        self.next_rel_num += 1;
        id
    }

    fn alloc_docpr_id(&mut self) -> usize {
        let id = self.next_docpr_id;
        self.next_docpr_id += 1;
        id
    }

    fn charge_bytes(&mut self, len: usize) -> Result<(), SessionError> {
        charge_export_bytes(&mut self.total_bytes_budget, self.max_total_bytes, len)
    }

    fn check_xml_growth(&mut self, before: usize) -> Result<(), SessionError> {
        self.charge_bytes(self.body_xml.len().saturating_sub(before))
    }

    fn record_omitted_image(&mut self, asset_id: &AssetId, reason: &str) {
        if self.warned_omitted_assets.insert(asset_id.clone()) {
            self.omitted_images
                .push(StructuredWarning::export_image_omitted(
                    asset_id.0.clone(),
                    reason,
                ));
        }
    }

    fn ensure_svg_placeholder(&mut self) -> Result<String, SessionError> {
        if let Some(ref rid) = self.svg_placeholder_rel_id {
            return Ok(rid.clone());
        }
        let png_bytes = build_minimal_png_placeholder()?;
        self.charge_bytes(png_bytes.len())?;
        let rid = self.alloc_rel_id();
        self.svg_placeholder_rel_id = Some(rid.clone());
        self.svg_placeholder_bytes = Some(png_bytes);
        Ok(rid)
    }

    /// Puts a picture of the manuscript in the file and returns its place in `media`.
    fn register_image(&mut self, asset_id: &AssetId) -> Result<Option<usize>, SessionError> {
        self.register_asset(asset_id, self.work.assets.get(asset_id))
    }

    fn register_asset(
        &mut self,
        asset_id: &AssetId,
        asset: Option<&'a Asset>,
    ) -> Result<Option<usize>, SessionError> {
        if let Some(&idx) = self.media_by_asset.get(asset_id) {
            return Ok(Some(idx));
        }
        if self.warned_omitted_assets.contains(asset_id) {
            return Ok(None);
        }
        let Some(asset) = asset else {
            self.record_omitted_image(asset_id, "missing from project assets");
            return Ok(None);
        };
        let Some((canon_mime, canon_ext)) =
            canonical_export_image_mime_ext(&asset.mime, &asset.bytes)
        else {
            self.record_omitted_image(asset_id, "unsupported or unrecognized image format");
            return Ok(None);
        };
        let (final_mime, final_ext, final_bytes, is_svg, intrinsic_dims): (
            &'static str,
            &'static str,
            Cow<'a, [u8]>,
            bool,
            Option<ImageIntrinsicDims>,
        ) = if canon_mime == "image/webp" {
            if self.total_bytes_budget >= self.max_total_bytes {
                return Err(SessionError::ProjectArchiveFull {
                    max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                });
            }
            // Check WebP dimensions without full pixel decode first so pixel bombs abort safely.
            let pre_dims = ImageReader::new(Cursor::new(&asset.bytes))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok());
            match pre_dims {
                Some((w, h))
                    if w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS => {}
                Some((w, h)) => {
                    self.record_omitted_image(
                        asset_id,
                        &format!("WebP dimensions {w}x{h} exceed pixel limit"),
                    );
                    return Ok(None);
                }
                None => {
                    self.record_omitted_image(asset_id, "unreadable WebP header");
                    return Ok(None);
                }
            }
            let decoded = match image::load_from_memory_with_format(&asset.bytes, ImageFormat::WebP)
            {
                Ok(img) => img,
                Err(e) => {
                    self.record_omitted_image(asset_id, &format!("failed to decode WebP: {e}"));
                    return Ok(None);
                }
            };
            let (width_px, height_px) = (decoded.width(), decoded.height());
            if width_px == 0
                || height_px == 0
                || u64::from(width_px) * u64::from(height_px) > MAX_IMAGE_PIXELS
            {
                self.record_omitted_image(asset_id, "invalid WebP dimensions");
                return Ok(None);
            }
            let mut png_out = Vec::new();
            if let Err(e) = decoded.write_to(&mut Cursor::new(&mut png_out), ImageFormat::Png) {
                self.record_omitted_image(asset_id, &format!("failed to encode PNG fallback: {e}"));
                return Ok(None);
            }
            // Enforce cumulative budget BEFORE retaining transcoded PNG bytes in RAM.
            self.charge_bytes(png_out.len())?;
            self.webp_transcoded_count = self.webp_transcoded_count.saturating_add(1);
            (
                "image/png",
                "png",
                Cow::Owned(png_out),
                false,
                Some(ImageIntrinsicDims::Raster {
                    width_px,
                    height_px,
                }),
            )
        } else if canon_mime == "image/svg+xml" {
            self.charge_bytes(asset.bytes.len())?;
            let _ = self.ensure_svg_placeholder()?;
            self.svg_compat_count = self.svg_compat_count.saturating_add(1);
            let dims = asset.cached_intrinsic_dims().ok();
            (
                "image/svg+xml",
                "svg",
                Cow::Borrowed(asset.bytes.as_slice()),
                true,
                dims,
            )
        } else {
            self.charge_bytes(asset.bytes.len())?;
            // An oversized image can have a valid aspect ratio even after inspection
            // cached a render rejection. Embedding original bytes needs only the header.
            let dims = crate::images::probe_image_intrinsic_dims(canon_mime, &asset.bytes).ok();
            (
                canon_mime,
                canon_ext,
                Cow::Borrowed(asset.bytes.as_slice()),
                false,
                dims,
            )
        };

        let (draw_w_mm, draw_h_mm) = match intrinsic_dims {
            Some(dims) => {
                let (aw, ah) = dims.aspect_dims();
                // Default natural display width ~75% of body width (or 96 DPI physical size if smaller).
                let nat_w_mm = dims
                    .raster_px()
                    .map_or(self.body_w_mm, |(w, _)| (f64::from(w) * 25.4) / 96.0);
                let target_w = nat_w_mm.min(self.body_w_mm).max(20.0);
                let target_h = (self.body_h_mm * 0.8).max(20.0);
                fit_contain_f64(aw, ah, target_w, target_h)
            }
            None => (self.body_w_mm * 0.75, self.body_w_mm * 0.5),
        };

        let width_emu = (draw_w_mm * MM_TO_EMU).round().max(9144.0) as i64;
        let height_emu = (draw_h_mm * MM_TO_EMU).round().max(9144.0) as i64;
        let seq = self.media.len() + 1;
        let filename = format!("img-{seq:04}.{final_ext}");
        let rel_id = self.alloc_rel_id();
        let idx = self.media.len();
        self.media.push(DocxMediaEntry {
            rel_id,
            filename,
            ext: final_ext,
            mime: final_mime,
            bytes: final_bytes,
            width_emu,
            height_emu,
            is_svg,
        });
        self.media_by_asset.insert(asset_id.clone(), idx);
        Ok(Some(idx))
    }

    fn emit_nodes(&mut self, nodes: &[ExportNode<'a>], depth: usize) -> Result<(), SessionError> {
        for node in nodes {
            let outline_lvl = depth.min(8);
            if !node.children.is_empty() {
                self.emit_structural_heading(structural_style_id(node), outline_lvl, node.title)?;
                if !node.blocks.is_empty() {
                    let resolved = resolve_export_blocks(
                        node.node_id,
                        node.blocks,
                        &self.project.image_overrides,
                        self.include_hidden_images,
                        &mut self.hidden_images_omitted,
                    );
                    let container_heading_level = depth + 1;
                    for blk in &resolved {
                        self.emit_block(blk, container_heading_level, false, BlockFlow::default())?;
                    }
                }
                self.emit_nodes(&node.children, depth + 1)?;
            } else {
                self.emit_structural_heading(structural_style_id(node), outline_lvl, node.title)?;
                let resolved = resolve_export_blocks(
                    node.node_id,
                    node.blocks,
                    &self.project.image_overrides,
                    self.include_hidden_images,
                    &mut self.hidden_images_omitted,
                );
                let chapter_heading_level = depth + 1;
                for blk in &resolved {
                    self.emit_block(blk, chapter_heading_level, false, BlockFlow::default())?;
                }
            }
        }
        Ok(())
    }

    fn emit_structural_heading(
        &mut self,
        style_id: &str,
        outline_lvl: usize,
        title: &str,
    ) -> Result<(), SessionError> {
        if self.total_bytes_budget.saturating_add(title.len()) > self.max_total_bytes {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            });
        }
        let before = self.body_xml.len();
        let _ = write!(
            self.body_xml,
            "<w:p><w:pPr><w:pStyle w:val=\"{style_id}\"/>"
        );
        if self.is_rtl {
            self.body_xml.push_str("<w:bidi/>");
        }
        let _ = write!(self.body_xml, "<w:outlineLvl w:val=\"{outline_lvl}\"/>");
        self.body_xml
            .push_str("</w:pPr><w:r><w:t xml:space=\"preserve\">");
        push_xml_text(&mut self.body_xml, title);
        self.body_xml.push_str("</w:t></w:r></w:p>\n");
        self.check_xml_growth(before)
    }

    fn emit_block(
        &mut self,
        blk: &ExportBlock<'a>,
        chapter_heading_level: usize,
        in_quote: bool,
        flow: BlockFlow,
    ) -> Result<(), SessionError> {
        let keep_next = flow.keep_next_xml();
        match blk {
            ExportBlock::Paragraph { content, align } => {
                let style = TextStyle::of(content, *align, in_quote);
                let before = self.body_xml.len();
                let _ = write!(
                    self.body_xml,
                    "<w:p><w:pPr><w:pStyle w:val=\"{}\"/>{keep_next}",
                    style.id()
                );
                if self.is_rtl {
                    self.body_xml.push_str("<w:bidi/>");
                }
                if flow.no_indent && matches!(style, TextStyle::Normal | TextStyle::Literal) {
                    self.body_xml.push_str("<w:ind w:firstLine=\"0\"/>");
                }
                if matches!(style, TextStyle::Quote | TextStyle::Literal)
                    && let Some(a) = align
                {
                    let _ = write!(self.body_xml, "<w:jc w:val=\"{}\"/>", jc_val(*a));
                }
                self.body_xml.push_str("</w:pPr>");
                self.check_xml_growth(before)?;
                self.emit_inlines(content, false, false, true)?;
                let close_before = self.body_xml.len();
                self.body_xml.push_str("</w:p>\n");
                self.check_xml_growth(close_before)?;
            }
            ExportBlock::Preformatted { content, .. } => {
                let before = self.body_xml.len();
                let _ = write!(
                    self.body_xml,
                    "<w:p><w:pPr><w:pStyle w:val=\"SourceCode\"/>{keep_next}"
                );
                if self.is_rtl {
                    self.body_xml.push_str("<w:bidi/>");
                }
                if in_quote {
                    self.body_xml
                        .push_str("<w:ind w:left=\"720\" w:right=\"720\"/>");
                }
                self.body_xml.push_str("</w:pPr>");
                self.check_xml_growth(before)?;
                self.emit_inlines(content, false, false, true)?;
                let close_before = self.body_xml.len();
                self.body_xml.push_str("</w:p>\n");
                self.check_xml_growth(close_before)?;
            }
            ExportBlock::Heading {
                level,
                content,
                align,
            } => {
                let lvl = (*level).clamp(2, 6);
                let word_lvl = chapter_heading_level + usize::from(lvl.saturating_sub(1).max(1));
                let (style_id, direct_outline): (String, Option<usize>) = if self.book_layout {
                    // The outline levels of these styles are below any that the contents pages
                    // list, which name chapters and not the headings inside them.
                    (format!("QuireHeading{lvl}"), None)
                } else if word_lvl <= 6 {
                    (format!("Heading{word_lvl}"), None)
                } else {
                    (format!("QuireHeading{lvl}"), Some((word_lvl - 1).min(8)))
                };
                let before = self.body_xml.len();
                let _ = write!(
                    self.body_xml,
                    "<w:p><w:pPr><w:pStyle w:val=\"{style_id}\"/>{keep_next}"
                );
                if self.is_rtl {
                    self.body_xml.push_str("<w:bidi/>");
                }
                if let Some(a) = align {
                    let _ = write!(self.body_xml, "<w:jc w:val=\"{}\"/>", jc_val(*a));
                }
                if let Some(ol) = direct_outline {
                    let _ = write!(self.body_xml, "<w:outlineLvl w:val=\"{ol}\"/>");
                }
                self.body_xml.push_str("</w:pPr>");
                self.check_xml_growth(before)?;
                self.emit_inlines(content, false, false, true)?;
                let close_before = self.body_xml.len();
                self.body_xml.push_str("</w:p>\n");
                self.check_xml_growth(close_before)?;
            }
            ExportBlock::SceneBreak => {
                // The style alone brings this back as a scene break, so the text can be any glyph.
                let glyph = escape_xml_text(self.layout.scene_break_glyph.trim());
                let glyph = if glyph.trim().is_empty() {
                    "* * *"
                } else {
                    glyph.as_str()
                };
                let before = self.body_xml.len();
                let _ = writeln!(
                    self.body_xml,
                    "<w:p><w:pPr><w:pStyle w:val=\"QuireSceneBreak\"/>{keep_next}</w:pPr><w:r><w:t xml:space=\"preserve\">{glyph}</w:t></w:r></w:p>"
                );
                self.check_xml_growth(before)?;
            }
            ExportBlock::BlockQuote(inner) => {
                for child in inner {
                    self.emit_block(child, chapter_heading_level, true, BlockFlow::default())?;
                }
            }
            ExportBlock::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                let num_id = if *ordered {
                    let style = list_style.unwrap_or(OrderedListStyle::Decimal);
                    let start_val = start.unwrap_or(1);
                    if self.ordered_list_nums.len() < 4_000 {
                        let id = 2u32 + self.ordered_list_nums.len() as u32;
                        self.ordered_list_nums.push((id, style, start_val));
                        id.to_string()
                    } else {
                        "2".to_string()
                    }
                } else {
                    "1".to_string()
                };
                for item in *items {
                    let style_id = if list_item_starts_with_literal_bullet(item) {
                        "QuireLiteralListItem"
                    } else {
                        "ListParagraph"
                    };
                    let before = self.body_xml.len();
                    let _ = write!(
                        self.body_xml,
                        "<w:p><w:pPr><w:pStyle w:val=\"{style_id}\"/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{num_id}\"/></w:numPr>"
                    );
                    if self.is_rtl {
                        self.body_xml.push_str("<w:bidi/>");
                    }
                    self.body_xml.push_str("</w:pPr>");
                    self.check_xml_growth(before)?;
                    self.emit_inlines(item, false, false, true)?;
                    let close_before = self.body_xml.len();
                    self.body_xml.push_str("</w:p>\n");
                    self.check_xml_growth(close_before)?;
                }
            }
            ExportBlock::Table { headers, rows } => {
                let cols = headers
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0));
                if cols == 0 {
                    return Ok(());
                }
                let body_twips = (self.body_w_mm * MM_TO_TWIPS).round().max(1440.0) as u32;
                let col_w = (body_twips / cols as u32).max(240);
                let tbl_before = self.body_xml.len();
                self.body_xml.push_str(
                    "<w:tbl><w:tblPr><w:tblBorders>\
                     <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"888888\"/>\
                     <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"888888\"/>\
                     <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                     </w:tblBorders></w:tblPr><w:tblGrid>",
                );
                for _ in 0..cols {
                    let _ = write!(self.body_xml, "<w:gridCol w:w=\"{col_w}\"/>");
                }
                self.body_xml.push_str("</w:tblGrid>");
                self.check_xml_growth(tbl_before)?;
                if !headers.is_empty() {
                    let h_before = self.body_xml.len();
                    self.body_xml
                        .push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
                    self.check_xml_growth(h_before)?;
                    for cell in *headers {
                        let c_before = self.body_xml.len();
                        self.body_xml
                            .push_str("<w:tc><w:p><w:pPr><w:pStyle w:val=\"QuireTableCell\"/>");
                        if self.is_rtl {
                            self.body_xml.push_str("<w:bidi/>");
                        }
                        self.body_xml.push_str("</w:pPr>");
                        self.check_xml_growth(c_before)?;
                        self.emit_inlines(cell, false, false, true)?;
                        let ce_before = self.body_xml.len();
                        self.body_xml.push_str("</w:p></w:tc>");
                        self.check_xml_growth(ce_before)?;
                    }
                    let hr_before = self.body_xml.len();
                    self.body_xml.push_str("</w:tr>");
                    self.check_xml_growth(hr_before)?;
                }
                for row in *rows {
                    let r_before = self.body_xml.len();
                    self.body_xml.push_str("<w:tr>");
                    self.check_xml_growth(r_before)?;
                    for cell in row {
                        let c_before = self.body_xml.len();
                        self.body_xml
                            .push_str("<w:tc><w:p><w:pPr><w:pStyle w:val=\"QuireTableCell\"/>");
                        if self.is_rtl {
                            self.body_xml.push_str("<w:bidi/>");
                        }
                        self.body_xml.push_str("</w:pPr>");
                        self.check_xml_growth(c_before)?;
                        self.emit_inlines(cell, false, false, true)?;
                        let ce_before = self.body_xml.len();
                        self.body_xml.push_str("</w:p></w:tc>");
                        self.check_xml_growth(ce_before)?;
                    }
                    let re_before = self.body_xml.len();
                    self.body_xml.push_str("</w:tr>");
                    self.check_xml_growth(re_before)?;
                }
                let te_before = self.body_xml.len();
                self.body_xml.push_str("</w:tbl>\n");
                self.check_xml_growth(te_before)?;
            }
            ExportBlock::Image {
                asset_id,
                alt,
                caption,
                ..
            } => {
                let Some(media) = self.register_image(asset_id)? else {
                    return Ok(());
                };
                let size = (self.media[media].width_emu, self.media[media].height_emu);
                let drawing = Drawing {
                    media,
                    cx: size.0,
                    cy: size.1,
                    room: size,
                    alt,
                    opacity: None,
                    rotation: ImageRotation::Deg0,
                    crop: [0.0; 4],
                };
                let look = FigureLook {
                    figure_p_pr: if self.book_layout && caption.is_some() {
                        "<w:keepNext/>"
                    } else {
                        keep_next
                    },
                    caption_p_pr: keep_next,
                    ..FigureLook::default()
                };
                self.emit_figure(&drawing, caption.as_deref(), &look)?;
            }
        }
        Ok(())
    }

    /// A picture of the manuscript in a paragraph of its own, with the caption the book gives it.
    fn emit_figure(
        &mut self,
        drawing: &Drawing<'_>,
        caption: Option<&str>,
        look: &FigureLook<'_>,
    ) -> Result<(), SessionError> {
        let before = self.body_xml.len();
        let drawing = self.inline_drawing_xml(drawing);
        let _ = writeln!(
            self.body_xml,
            "<w:p><w:pPr><w:pStyle w:val=\"QuireFigure\"/>{}</w:pPr><w:r>{}{drawing}</w:r></w:p>",
            look.figure_p_pr, look.figure_r_pr
        );
        if let Some(caption) = caption {
            if self.total_bytes_budget.saturating_add(caption.len()) > self.max_total_bytes {
                return Err(SessionError::ProjectArchiveFull {
                    max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                });
            }
            let _ = write!(
                self.body_xml,
                "<w:p><w:pPr><w:pStyle w:val=\"Caption\"/>{}",
                look.caption_p_pr
            );
            if self.is_rtl {
                self.body_xml.push_str("<w:bidi/>");
            }
            self.body_xml
                .push_str("</w:pPr><w:r><w:t xml:space=\"preserve\">");
            push_xml_text(&mut self.body_xml, caption);
            self.body_xml.push_str("</w:t></w:r></w:p>\n");
        }
        self.check_xml_growth(before)
    }

    /// A picture of the file as part of a line. A line keeps room for the size that a picture has
    /// before it turns, so one that lies on its side comes in a group of the size that it takes up.
    /// A reader that knows no groups takes the picture alone.
    fn inline_drawing_xml(&mut self, drawing: &Drawing<'_>) -> String {
        let id = self.alloc_docpr_id();
        let alone = drawing.alone();
        let shape = InlineShape {
            size: (alone.cx, alone.cy),
            overhang: alone.turned_overhang_xml(),
            uri: DRAWING_PICTURE_NS,
            shape: self.picture_xml(&alone, id, (0, 0)),
        };
        let alone = self.inline_shape_xml(drawing, id, &shape);
        if !drawing.rotation.swaps_dimensions() {
            return alone;
        }
        let &Drawing { cx, cy, .. } = drawing;
        let (group_id, id) = (self.alloc_docpr_id(), self.alloc_docpr_id());
        // The picture turns around its middle, which is the middle of the group.
        let picture = self.picture_xml(drawing, id, ((cy - cx) / 2, (cx - cy) / 2));
        let group = InlineShape {
            size: (cy, cx),
            overhang: String::new(),
            uri: DRAWING_GROUP_NS,
            shape: format!(
                "<wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm>\
                 <a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cy}\" cy=\"{cx}\"/>\
                 <a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"{cy}\" cy=\"{cx}\"/>\
                 </a:xfrm></wpg:grpSpPr>{picture}</wpg:wgp>"
            ),
        };
        let group = self.inline_shape_xml(drawing, group_id, &group);
        format!(
            "<mc:AlternateContent \
             xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
             xmlns:wpg=\"{DRAWING_GROUP_NS}\">\
             <mc:Choice Requires=\"wpg\">{group}</mc:Choice>\
             <mc:Fallback>{alone}</mc:Fallback></mc:AlternateContent>"
        )
    }

    fn inline_shape_xml(&self, drawing: &Drawing<'_>, id: usize, inline: &InlineShape) -> String {
        let InlineShape {
            size: (cx, cy),
            overhang,
            uri,
            shape,
        } = inline;
        let name = escape_xml_attr(&self.media[drawing.media].filename);
        let descr_attr = if drawing.alt.trim().is_empty() {
            String::new()
        } else {
            format!(" descr=\"{}\"", escape_xml_attr(drawing.alt))
        };
        format!(
            "<w:drawing>\
             <wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
               <wp:extent cx=\"{cx}\" cy=\"{cy}\"/>{overhang}\
               <wp:docPr id=\"{id}\" name=\"{name}\"{descr_attr}/>\
               <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
                 <a:graphicData uri=\"{uri}\">{shape}</a:graphicData>\
               </a:graphic>\
             </wp:inline>\
             </w:drawing>"
        )
    }

    /// The `pic:pic` of a drawing, with its top left corner here before it turns.
    fn picture_xml(&self, drawing: &Drawing<'_>, id: usize, (x, y): (i64, i64)) -> String {
        let &Drawing { cx, cy, .. } = drawing;
        let turn = drawing.turn_xml();
        let crop = drawing.crop_xml();
        let entry = &self.media[drawing.media];
        let media_rel = &entry.rel_id;
        let name = escape_xml_attr(&entry.filename);
        let fade = drawing
            .opacity
            .map(|o| {
                format!(
                    "<a:alphaModFix amt=\"{}\"/>",
                    (o * 100_000.0).round() as u32
                )
            })
            .unwrap_or_default();
        let blip_xml = if entry.is_svg {
            let png_rid = self.svg_placeholder_rel_id.as_deref().unwrap_or_default();
            format!(
                "<a:blip r:embed=\"{png_rid}\">\
                   {fade}<a:extLst>\
                     <a:ext uri=\"{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}\">\
                       <asvg:svgBlip xmlns:asvg=\"http://schemas.microsoft.com/office/drawing/2016/SVG/main\" r:embed=\"{media_rel}\"/>\
                     </a:ext>\
                   </a:extLst>\
                 </a:blip>"
            )
        } else if fade.is_empty() {
            format!("<a:blip r:embed=\"{media_rel}\"/>")
        } else {
            format!("<a:blip r:embed=\"{media_rel}\">{fade}</a:blip>")
        };
        format!(
            "<pic:pic xmlns:pic=\"{DRAWING_PICTURE_NS}\">\
               <pic:nvPicPr>\
                 <pic:cNvPr id=\"{id}\" name=\"{name}\"/>\
                 <pic:cNvPicPr/>\
               </pic:nvPicPr>\
               <pic:blipFill>{blip_xml}{crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
               <pic:spPr>\
                 <a:xfrm{turn}><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
                 <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
               </pic:spPr>\
             </pic:pic>"
        )
    }

    fn emit_inlines(
        &mut self,
        inlines: &'a [Inline],
        bold: bool,
        italic: bool,
        allow_footnotes: bool,
    ) -> Result<(), SessionError> {
        let footnotes = if allow_footnotes {
            Some(&mut self.footnotes)
        } else {
            None
        };
        emit_inlines_into(
            &mut self.body_xml,
            inlines,
            bold,
            italic,
            self.is_rtl,
            &self.ruby_lid,
            footnotes,
            &mut self.total_bytes_budget,
            self.max_total_bytes,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_inlines_into<'a>(
    out: &mut String,
    inlines: &'a [Inline],
    bold: bool,
    italic: bool,
    is_rtl: bool,
    ruby_lid: &str,
    mut footnotes: Option<&mut Vec<&'a [Inline]>>,
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<(), SessionError> {
    for inl in inlines {
        match inl {
            Inline::Text(s) => {
                emit_text_run(
                    out,
                    s,
                    bold,
                    italic,
                    None,
                    is_rtl,
                    used_bytes,
                    max_total_bytes,
                )?;
            }
            Inline::Emphasis(children) => {
                emit_inlines_into(
                    out,
                    children,
                    bold,
                    true,
                    is_rtl,
                    ruby_lid,
                    footnotes.as_deref_mut(),
                    used_bytes,
                    max_total_bytes,
                )?;
            }
            Inline::Strong(children) => {
                emit_inlines_into(
                    out,
                    children,
                    true,
                    italic,
                    is_rtl,
                    ruby_lid,
                    footnotes.as_deref_mut(),
                    used_bytes,
                    max_total_bytes,
                )?;
            }
            Inline::Superscript(s) => {
                emit_text_run(
                    out,
                    s,
                    bold,
                    italic,
                    Some("superscript"),
                    is_rtl,
                    used_bytes,
                    max_total_bytes,
                )?;
            }
            Inline::Subscript(s) => {
                emit_text_run(
                    out,
                    s,
                    bold,
                    italic,
                    Some("subscript"),
                    is_rtl,
                    used_bytes,
                    max_total_bytes,
                )?;
            }
            Inline::LineBreak => {
                let before = out.len();
                out.push_str("<w:r><w:br/></w:r>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
            }
            Inline::Ruby { base, annotation } => {
                if used_bytes
                    .saturating_add(base.len())
                    .saturating_add(annotation.len())
                    > max_total_bytes
                {
                    return Err(SessionError::ProjectArchiveFull {
                        max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                    });
                }
                let before = out.len();
                let mut rpr = String::new();
                push_run_rpr(&mut rpr, bold, italic, None, is_rtl);
                let _ = write!(
                    out,
                    "<w:r>{rpr}<w:ruby>\
                       <w:rubyPr>\
                         <w:rubyAlign w:val=\"distributeSpace\"/>\
                         <w:hps w:val=\"10\"/>\
                         <w:hpsRaise w:val=\"18\"/>\
                         <w:hpsBaseText w:val=\"20\"/>\
                         <w:lid w:val=\"{}\"/>\
                       </w:rubyPr>\
                       <w:rt><w:r><w:rPr><w:sz w:val=\"10\"/></w:rPr><w:t xml:space=\"preserve\">",
                    escape_xml_attr(ruby_lid)
                );
                push_xml_text(out, annotation);
                out.push_str("</w:t></w:r></w:rt><w:rubyBase><w:r>");
                out.push_str(&rpr);
                out.push_str("<w:t xml:space=\"preserve\">");
                push_xml_text(out, base);
                out.push_str("</w:t></w:r></w:rubyBase></w:ruby></w:r>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
            }
            Inline::Footnote(children) => {
                if let Some(ref mut fns) = footnotes {
                    let before = out.len();
                    fns.push(children);
                    let id = fns.len();
                    let _ = write!(
                        out,
                        "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
                    );
                    charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                } else {
                    emit_inlines_into(
                        out,
                        children,
                        bold,
                        italic,
                        is_rtl,
                        ruby_lid,
                        None,
                        used_bytes,
                        max_total_bytes,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn push_run_rpr(
    out: &mut String,
    bold: bool,
    italic: bool,
    vert_align: Option<&str>,
    is_rtl: bool,
) {
    if !bold && !italic && vert_align.is_none() && !is_rtl {
        return;
    }
    out.push_str("<w:rPr>");
    if bold {
        out.push_str("<w:b/><w:bCs/>");
    }
    if italic {
        out.push_str("<w:i/><w:iCs/>");
    }
    if let Some(va) = vert_align {
        let _ = write!(out, "<w:vertAlign w:val=\"{va}\"/>");
    }
    if is_rtl {
        out.push_str("<w:rtl/>");
    }
    out.push_str("</w:rPr>");
}

#[allow(clippy::too_many_arguments)]
fn emit_text_run(
    out: &mut String,
    text: &str,
    bold: bool,
    italic: bool,
    vert_align: Option<&str>,
    is_rtl: bool,
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<(), SessionError> {
    if text.is_empty() {
        return Ok(());
    }
    if used_bytes.saturating_add(text.len()) > max_total_bytes {
        return Err(SessionError::ProjectArchiveFull {
            max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
        });
    }
    let before = out.len();
    out.push_str("<w:r>");
    push_run_rpr(out, bold, italic, vert_align, is_rtl);
    out.push_str("<w:t xml:space=\"preserve\">");
    push_xml_text(out, text);
    out.push_str("</w:t></w:r>");
    charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)
}

/// The style that brings a node back with its kind.
fn structural_style_id(node: &ExportNode<'_>) -> &'static str {
    match (node.children.is_empty(), node.kind) {
        (false, NodeKind::Book) => "QuireBook",
        (false, NodeKind::Volume) => "QuireVolume",
        (false, _) => "QuirePart",
        (true, NodeKind::FrontMatter) => "QuireFrontMatter",
        (true, NodeKind::BackMatter) => "QuireBackMatter",
        (true, _) => "QuireChapter",
    }
}

fn jc_val(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn has_containers(nodes: &[ExportNode<'_>]) -> bool {
    nodes.iter().any(|n| !n.children.is_empty())
}

fn build_minimal_png_placeholder() -> Result<Vec<u8>, SessionError> {
    let img = RgbaImage::from_pixel(1, 1, Rgba([220, 220, 220, 255]));
    let mut out = Vec::with_capacity(128);
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| SessionError::InvalidInput(format!("encode SVG fallback PNG: {e}")))?;
    Ok(out)
}

fn build_content_types_xml(
    media: &[DocxMediaEntry<'_>],
    has_svg_placeholder: bool,
    has_footnotes: bool,
    margin_parts: &[MarginPart],
) -> String {
    let mut exts: BTreeMap<String, &'static str> = BTreeMap::new();
    for m in media {
        exts.entry(m.ext.to_ascii_lowercase()).or_insert(m.mime);
    }
    if has_svg_placeholder {
        exts.entry("png".to_string()).or_insert("image/png");
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
           <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
           <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n",
    );
    for (ext, mime) in exts {
        let _ = writeln!(
            out,
            "  <Default Extension=\"{}\" ContentType=\"{}\"/>",
            escape_xml_attr(&ext),
            escape_xml_attr(mime)
        );
    }
    out.push_str(
        "  <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\n\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\n\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\n\
         <Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\n\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\n",
    );
    if has_footnotes {
        out.push_str(
            "  <Override PartName=\"/word/footnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/>\n",
        );
    }
    for part in margin_parts {
        let _ = writeln!(
            out,
            "  <Override PartName=\"/word/{}\" ContentType=\"{}\"/>",
            part.filename,
            part.kind.content_type()
        );
    }
    out.push_str("</Types>\n");
    out
}

fn build_root_rels_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
           <Relationship Id=\"rId1\" Type=\"{REL_TYPE_OFFICE_DOC}\" Target=\"word/document.xml\"/>\n\
           <Relationship Id=\"rId2\" Type=\"{REL_TYPE_CORE_PROPS}\" Target=\"docProps/core.xml\"/>\n\
         </Relationships>\n"
    )
}

fn build_core_xml(
    title: &str,
    authors: &[String],
    lang: Option<&str>,
    modified_utc: &str,
) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n",
    );
    let _ = writeln!(out, "  <dc:title>{}</dc:title>", escape_xml_text(title));
    let clean_authors: Vec<&str> = authors
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !clean_authors.is_empty() {
        let joined = clean_authors.join("; ");
        let _ = writeln!(
            out,
            "  <dc:creator>{}</dc:creator>",
            escape_xml_text(&joined)
        );
    }
    if let Some(l) = lang.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = writeln!(out, "  <dc:language>{}</dc:language>", escape_xml_text(l));
    }
    let _ = writeln!(
        out,
        "  <dcterms:modified xsi:type=\"dcterms:W3CDTF\">{}</dcterms:modified>",
        escape_xml_text(modified_utc)
    );
    out.push_str("</cp:coreProperties>\n");
    out
}

/// Asks Word for one font family in every script. A blank name, or one Word would refuse, asks for
/// nothing and leaves the choice to the style it is based on.
fn run_fonts_xml(family: &str) -> String {
    let family = family.trim();
    if family.encode_utf16().count() > MAX_DOCX_FONT_NAME_CHARS {
        return String::new();
    }
    let name = escape_xml_attr(family);
    if name.is_empty() {
        return String::new();
    }
    format!(
        "<w:rFonts w:ascii=\"{name}\" w:hAnsi=\"{name}\" w:cs=\"{name}\" w:eastAsia=\"{name}\"/>"
    )
}

/// The styles of the clean manuscript's titles and of its subheadings below `Heading6`.
fn clean_title_styles_xml(containerized: bool, natural_jc: &str, title_fonts: &str) -> String {
    let title_r_pr = if title_fonts.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{title_fonts}</w:rPr>")
    };
    let leaf_base = if containerized {
        "Heading2"
    } else {
        "Heading1"
    };
    format!(
        "<w:style w:type=\"paragraph\" w:styleId=\"QuireBook\">\n\
             <w:name w:val=\"QuireBook\"/><w:basedOn w:val=\"Heading1\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireVolume\">\n\
             <w:name w:val=\"QuireVolume\"/><w:basedOn w:val=\"Heading2\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuirePart\">\n\
             <w:name w:val=\"QuirePart\"/><w:basedOn w:val=\"Heading1\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireFrontMatter\">\n\
             <w:name w:val=\"QuireFrontMatter\"/><w:basedOn w:val=\"{leaf_base}\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireChapter\">\n\
             <w:name w:val=\"QuireChapter\"/><w:basedOn w:val=\"{leaf_base}\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireBackMatter\">\n\
             <w:name w:val=\"QuireBackMatter\"/><w:basedOn w:val=\"{leaf_base}\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>{title_r_pr}\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireHeading2\">\n\
             <w:name w:val=\"QuireHeading2\"/><w:basedOn w:val=\"Heading6\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"6\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireHeading3\">\n\
             <w:name w:val=\"QuireHeading3\"/><w:basedOn w:val=\"Heading6\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"6\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireHeading4\">\n\
             <w:name w:val=\"QuireHeading4\"/><w:basedOn w:val=\"Heading6\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"6\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireHeading5\">\n\
             <w:name w:val=\"QuireHeading5\"/><w:basedOn w:val=\"Heading6\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"7\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireHeading6\">\n\
             <w:name w:val=\"QuireHeading6\"/><w:basedOn w:val=\"Heading6\"/>\n\
             <w:pPr><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"8\"/></w:pPr>\n\
           </w:style>\n"
    )
}

/// The style that a paragraph of the text has in the file. What writes the paragraph, what defines
/// the style and what measures the lines all take it from here, so they agree on how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextStyle {
    /// Aligned as the book is.
    Normal,
    /// With an alignment of its own.
    Aligned(TextAlign),
    /// Words that an import would take for a scene break in another style.
    Literal,
    Quote,
}

impl TextStyle {
    fn of(content: &[Inline], align: Option<TextAlign>, in_quote: bool) -> Self {
        if in_quote {
            Self::Quote
        } else if reads_back_as_scene_break(content) {
            Self::Literal
        } else {
            align.map_or(Self::Normal, Self::Aligned)
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Aligned(TextAlign::Left) => "QuireAlignLeft",
            Self::Aligned(TextAlign::Center) => "QuireAlignCenter",
            Self::Aligned(TextAlign::Right) => "QuireAlignRight",
            Self::Literal => "QuireLiteralParagraph",
            Self::Quote => "Quote",
        }
    }

    /// Every style is based on `Normal` and changes only what it says here. The first line of a
    /// paragraph with an alignment of its own starts where the others do.
    fn look(self, layout: &LayoutSpec) -> ParagraphLook {
        let normal = ParagraphLook::normal(layout);
        match self {
            Self::Normal | Self::Literal => normal,
            Self::Aligned(_) => ParagraphLook {
                first_line: 0,
                ..normal
            },
            Self::Quote => ParagraphLook {
                before: 120,
                indent: 720,
                first_line: 0,
                ..normal
            },
        }
    }
}

/// How a style of the file sets the lines of its paragraphs, in the whole units that Word reads.
/// What measures a paragraph takes this too: the settings of the book are not always those of the
/// file, which has limits of its own.
struct ParagraphLook {
    half_pt: u32,
    /// The least height of a line in twips, or 0 where the font alone sets it.
    leading: u32,
    /// The space above the paragraph, in twips.
    before: u32,
    /// The indent at each end of the lines, in twips.
    indent: u32,
    /// How much further the first line starts, in twips.
    first_line: u32,
}

impl ParagraphLook {
    /// The style `Caption`.
    const CAPTION: Self = Self {
        half_pt: 17,
        leading: 0,
        before: 60,
        indent: 0,
        first_line: 0,
    };

    /// The style `Normal`.
    fn normal(layout: &LayoutSpec) -> Self {
        let first_line = if layout.indent_em > 0.0 {
            (layout.indent_em * layout.font_size_pt * TWIPS_PER_PT)
                .round()
                .clamp(0.0, 1440.0) as u32
        } else {
            0
        };
        let leading_pt = BOUNDS.layout.leading_pt.clamp(layout.leading_pt);
        Self {
            half_pt: (layout.font_size_pt * 2.0).round().clamp(14.0, 48.0) as u32,
            leading: (leading_pt * TWIPS_PER_PT).round() as u32,
            before: 0,
            indent: 0,
            first_line,
        }
    }

    fn size_pt(&self) -> f64 {
        f64::from(self.half_pt) / 2.0
    }
}

fn build_styles_xml(
    layout: &LayoutSpec,
    lang: Option<&str>,
    containerized: bool,
    is_rtl: bool,
    book: Option<&BookStyles>,
) -> String {
    let normal = TextStyle::Normal.look(layout);
    let body_half_pt = normal.half_pt;
    let code_half_pt = (layout.font_size_pt * 1.8).round().clamp(12.0, 44.0) as u32;
    let natural_jc = if is_rtl { "right" } else { "left" };
    let normal_jc = if layout.justify {
        "<w:jc w:val=\"both\"/>"
    } else {
        ""
    };
    let normal_ind = if normal.first_line > 0 {
        format!("<w:ind w:firstLine=\"{}\"/>", normal.first_line)
    } else {
        String::new()
    };
    // `atLeast` keeps the book's leading and lets a line with ruby or a raised note grow. Captions
    // and footnotes, set smaller, go back to single spacing.
    let leading_twips = normal.leading;
    let align_styles = [TextAlign::Left, TextAlign::Center, TextAlign::Right]
        .map(|align| {
            let style = TextStyle::Aligned(align);
            let (id, jc) = (style.id(), jc_val(align));
            let first_line = style.look(layout).first_line;
            format!(
                "<w:style w:type=\"paragraph\" w:styleId=\"{id}\">\n\
             <w:name w:val=\"{id}\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:ind w:firstLine=\"{first_line}\"/><w:jc w:val=\"{jc}\"/></w:pPr>\n\
           </w:style>\n"
            )
        })
        .concat();
    let quote = TextStyle::Quote.look(layout);
    let (quote_space, quote_indent, quote_first_line) =
        (quote.before, quote.indent, quote.first_line);
    let caption = ParagraphLook::CAPTION;
    let (caption_half_pt, caption_space) = (caption.half_pt, caption.before);
    let widow_control = if layout.widow_orphan_control {
        "<w:widowControl/>"
    } else {
        "<w:widowControl w:val=\"0\"/>"
    };
    let body_fonts = run_fonts_xml(&layout.font_family);
    let code_fonts = run_fonts_xml(layout.monospace_font().unwrap_or_default());
    // Print sets the heading font on titles only. `Heading2`..`Heading6` and `QuireHeading*` also
    // hold the subheadings inside a chapter, which stay in the body font, so the styles that only
    // ever hold a title carry it.
    let title_fonts = run_fonts_xml(layout.chapter_heading_font.as_deref().unwrap_or_default());
    let lang_xml = lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|l| {
            let esc = escape_xml_attr(l);
            format!("<w:lang w:val=\"{esc}\" w:eastAsia=\"{esc}\" w:bidi=\"{esc}\"/>")
        })
        .unwrap_or_default();
    let clean_titles;
    let (title_styles, generated_styles) = match book {
        Some(book) => (book.titles.as_str(), book.generated.as_str()),
        None => {
            clean_titles = clean_title_styles_xml(containerized, natural_jc, &title_fonts);
            (clean_titles.as_str(), "")
        }
    };

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
           <w:docDefaults>\n\
             <w:rPrDefault><w:rPr>{body_fonts}<w:sz w:val=\"{body_half_pt}\"/><w:szCs w:val=\"{body_half_pt}\"/>{lang_xml}</w:rPr></w:rPrDefault>\n\
             <w:pPrDefault/>\n\
           </w:docDefaults>\n\
           <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\n\
             <w:name w:val=\"Normal\"/>\n\
             <w:pPr>{widow_control}<w:spacing w:after=\"0\" w:line=\"{leading_twips}\" w:lineRule=\"atLeast\"/>{normal_ind}{normal_jc}</w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading1\">\n\
             <w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"360\" w:after=\"160\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"0\"/></w:pPr>\n\
             <w:rPr>{title_fonts}<w:b/><w:sz w:val=\"36\"/><w:szCs w:val=\"36\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading2\">\n\
             <w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"280\" w:after=\"120\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"1\"/></w:pPr>\n\
             <w:rPr><w:b/><w:sz w:val=\"30\"/><w:szCs w:val=\"30\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading3\">\n\
             <w:name w:val=\"heading 3\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"220\" w:after=\"100\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"2\"/></w:pPr>\n\
             <w:rPr><w:b/><w:sz w:val=\"26\"/><w:szCs w:val=\"26\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading4\">\n\
             <w:name w:val=\"heading 4\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"180\" w:after=\"80\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"3\"/></w:pPr>\n\
             <w:rPr><w:b/><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading5\">\n\
             <w:name w:val=\"heading 5\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"160\" w:after=\"60\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"4\"/></w:pPr>\n\
             <w:rPr><w:b/><w:i/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Heading6\">\n\
             <w:name w:val=\"heading 6\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:keepNext/><w:spacing w:before=\"140\" w:after=\"60\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/><w:outlineLvl w:val=\"5\"/></w:pPr>\n\
             <w:rPr><w:i/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr>\n\
           </w:style>\n\
         {title_styles}\
         {align_styles}\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireLiteralParagraph\">\n\
             <w:name w:val=\"QuireLiteralParagraph\"/><w:basedOn w:val=\"Normal\"/>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireSceneBreak\">\n\
             <w:name w:val=\"QuireSceneBreak\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"180\" w:after=\"180\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireFigure\">\n\
             <w:name w:val=\"QuireFigure\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"120\" w:after=\"60\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireTableCell\">\n\
             <w:name w:val=\"QuireTableCell\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"0\" w:after=\"40\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"SourceCode\">\n\
             <w:name w:val=\"Source Code\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"120\" w:after=\"120\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>\n\
             <w:rPr>{code_fonts}<w:sz w:val=\"{code_half_pt}\"/><w:szCs w:val=\"{code_half_pt}\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Quote\">\n\
             <w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"{quote_space}\" w:after=\"{quote_space}\"/><w:ind w:left=\"{quote_indent}\" w:right=\"{quote_indent}\" w:firstLine=\"{quote_first_line}\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"Caption\">\n\
             <w:name w:val=\"caption\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:before=\"{caption_space}\" w:after=\"160\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/></w:pPr>\n\
             <w:rPr><w:i/><w:sz w:val=\"{caption_half_pt}\"/><w:szCs w:val=\"{caption_half_pt}\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\">\n\
             <w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:ind w:left=\"720\" w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"QuireLiteralListItem\">\n\
             <w:name w:val=\"QuireLiteralListItem\"/><w:basedOn w:val=\"ListParagraph\"/>\n\
           </w:style>\n\
           <w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\">\n\
             <w:name w:val=\"footnote text\"/><w:basedOn w:val=\"Normal\"/>\n\
             <w:pPr><w:spacing w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"{natural_jc}\"/></w:pPr>\n\
             <w:rPr><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/></w:rPr>\n\
           </w:style>\n\
           <w:style w:type=\"character\" w:styleId=\"FootnoteReference\">\n\
             <w:name w:val=\"footnote reference\"/>\n\
             <w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr>\n\
           </w:style>\n\
         {generated_styles}\
         </w:styles>\n"
    )
}

fn build_numbering_xml(ordered_list_nums: &[(u32, OrderedListStyle, u32)]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
  <w:abstractNum w:abstractNumId=\"0\">\n\
    <w:lvl w:ilvl=\"0\">\n\
      <w:start w:val=\"1\"/>\n\
      <w:numFmt w:val=\"bullet\"/>\n\
      <w:lvlText w:val=\"•\"/>\n\
      <w:lvlJc w:val=\"left\"/>\n\
      <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\n\
    </w:lvl>\n\
  </w:abstractNum>\n",
    );
    let ordered_styles = [
        (1u8, OrderedListStyle::Decimal),
        (2u8, OrderedListStyle::LowerAlpha),
        (3u8, OrderedListStyle::UpperAlpha),
        (4u8, OrderedListStyle::LowerRoman),
        (5u8, OrderedListStyle::UpperRoman),
    ];
    for (abs_id, style) in ordered_styles {
        let fmt = style.docx_num_fmt();
        let _ = write!(
            out,
            "  <w:abstractNum w:abstractNumId=\"{abs_id}\">\n\
    <w:lvl w:ilvl=\"0\">\n\
      <w:start w:val=\"1\"/>\n\
      <w:numFmt w:val=\"{fmt}\"/>\n\
      <w:lvlText w:val=\"%1.\"/>\n\
      <w:lvlJc w:val=\"left\"/>\n\
      <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\n\
    </w:lvl>\n\
  </w:abstractNum>\n"
        );
    }
    out.push_str("  <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\n");
    if ordered_list_nums.is_empty() {
        out.push_str("  <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\n");
    } else {
        for &(num_id, style, start_val) in ordered_list_nums {
            let abs_id: u8 = match style {
                OrderedListStyle::Decimal => 1,
                OrderedListStyle::LowerAlpha => 2,
                OrderedListStyle::UpperAlpha => 3,
                OrderedListStyle::LowerRoman => 4,
                OrderedListStyle::UpperRoman => 5,
            };
            if start_val != 1 {
                let _ = writeln!(
                    out,
                    "  <w:num w:numId=\"{num_id}\"><w:abstractNumId w:val=\"{abs_id}\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start_val}\"/></w:lvlOverride></w:num>"
                );
            } else {
                let _ = writeln!(
                    out,
                    "  <w:num w:numId=\"{num_id}\"><w:abstractNumId w:val=\"{abs_id}\"/></w:num>"
                );
            }
        }
    }
    out.push_str("</w:numbering>\n");
    out
}

fn build_footnotes_xml(
    footnotes: &[&[Inline]],
    is_rtl: bool,
    ruby_lid: &str,
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<String, SessionError> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:footnotes xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
           <w:footnote w:type=\"separator\" w:id=\"-1\">\n\
             <w:p><w:r><w:separator/></w:r></w:p>\n\
           </w:footnote>\n\
           <w:footnote w:type=\"continuationSeparator\" w:id=\"0\">\n\
             <w:p><w:r><w:continuationSeparator/></w:r></w:p>\n\
           </w:footnote>\n",
    );
    charge_export_bytes(used_bytes, max_total_bytes, out.len())?;
    for (idx, note) in footnotes.iter().enumerate() {
        let before = out.len();
        let id = idx + 1;
        let _ = write!(
            out,
            "  <w:footnote w:id=\"{id}\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/>"
        );
        if is_rtl {
            out.push_str("<w:bidi/>");
        }
        out.push_str(
            "</w:pPr><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>",
        );
        charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
        emit_inlines_into(
            &mut out,
            note,
            false,
            false,
            is_rtl,
            ruby_lid,
            None,
            used_bytes,
            max_total_bytes,
        )?;
        let close_before = out.len();
        out.push_str("</w:p></w:footnote>\n");
        charge_export_bytes(used_bytes, max_total_bytes, out.len() - close_before)?;
    }
    let end_before = out.len();
    out.push_str("</w:footnotes>\n");
    charge_export_bytes(used_bytes, max_total_bytes, out.len() - end_before)?;
    Ok(out)
}

/// Refuses a file for which `build_doc_rels_xml` would write more relationships than an import
/// reads, because the pictures past the limit would not come back.
fn check_relationship_count(
    media: &[DocxMediaEntry<'_>],
    has_svg_placeholder: bool,
    has_footnotes: bool,
    margin_parts: &[MarginPart],
) -> Result<(), SessionError> {
    // Styles, numbering and settings.
    let count = 3
        + usize::from(has_footnotes)
        + usize::from(has_svg_placeholder)
        + media.len()
        + margin_parts.len();
    if count <= MAX_DOCX_RELATIONSHIPS {
        return Ok(());
    }
    Err(SessionError::Rejected {
        reason: ErrorReason::DocxRelationshipLimit,
        message: format!(
            "the .docx file would need {count} package relationships for its pictures, headers, \
             footers and other parts, more than the {MAX_DOCX_RELATIONSHIPS} that an import reads \
             back; export one volume at a time or fewer pictures"
        ),
    })
}

/// The relationships of the body. An import reads them in this order up to a limit, so all that the
/// manuscript needs comes before what only a layout adds: the first `manuscript_media` of `media`,
/// and the placeholder where one of those is an SVG.
fn build_doc_rels_xml(
    media: &[DocxMediaEntry<'_>],
    manuscript_media: usize,
    svg_placeholder_rel_id: Option<&str>,
    has_footnotes: bool,
    margin_parts: &[MarginPart],
) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
           <Relationship Id=\"rId1\" Type=\"{REL_TYPE_STYLES}\" Target=\"styles.xml\"/>\n\
           <Relationship Id=\"rId2\" Type=\"{REL_TYPE_NUMBERING}\" Target=\"numbering.xml\"/>\n\
           <Relationship Id=\"rId4\" Type=\"{REL_TYPE_SETTINGS}\" Target=\"settings.xml\"/>\n"
    );
    if has_footnotes {
        let _ = writeln!(
            out,
            "  <Relationship Id=\"rId3\" Type=\"{REL_TYPE_FOOTNOTES}\" Target=\"footnotes.xml\"/>"
        );
    }
    let mut images: Vec<(&str, &str)> = (media.iter())
        .map(|m| (m.rel_id.as_str(), m.filename.as_str()))
        .collect();
    if let Some(id) = svg_placeholder_rel_id {
        let is_of_manuscript = media[..manuscript_media].iter().any(|m| m.is_svg);
        let at = if is_of_manuscript {
            0
        } else {
            manuscript_media
        };
        images.insert(at, (id, "svg-fallback.png"));
    }
    for (id, filename) in images {
        let _ = writeln!(
            out,
            "  <Relationship Id=\"{}\" Type=\"{REL_TYPE_IMAGE}\" Target=\"media/{}\"/>",
            escape_xml_attr(id),
            escape_xml_attr(filename)
        );
    }
    for part in margin_parts {
        let _ = writeln!(
            out,
            "  <Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"/>",
            part.rel_id,
            part.kind.relationship_type(),
            part.filename
        );
    }
    out.push_str("</Relationships>\n");
    out
}

const DOCUMENT_XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">\n\
<w:body>\n";

const DOCUMENT_XML_FOOTER: &str = "</w:body>\n</w:document>\n";

/// `w:mirrorMargins` makes the section margins inner and outer ones: even pages swap left and
/// right. `after_margins` holds the settings that CT_Settings orders after it.
fn build_settings_xml(after_margins: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
<w:mirrorMargins/>\n\
{after_margins}\
</w:settings>\n"
    )
}

/// What the parts beside the body take from the way it was laid out.
struct BodyFrame {
    /// How many of the first entries of `DocxBuildCtx::media` the manuscript shows.
    manuscript_media: usize,
    margin_parts: Vec<MarginPart>,
    styles: Option<BookStyles>,
    settings_xml: String,
    /// The `w:sectPr` of the last section, which ends the body.
    last_sect_pr_xml: String,
    /// First page number when Word's page-number-based facing parity may diverge from print.
    parity_warning: Option<u16>,
}

/// What a section of a book layout sets apart from its pages, as `w:sectPr` children.
#[derive(Default)]
struct SectionProps {
    /// `w:headerReference` and `w:footerReference`.
    margin_refs: String,
    /// `w:type`: the break before the section.
    start: &'static str,
    /// `w:pgNumType w:start="N"`, restarting printed page numbering at this section.
    page_num_start: Option<u16>,
    /// `w:vAlign`.
    vertical_align: &'static str,
    /// `w:titlePg`.
    title_page: &'static str,
}

/// The pages of the whole file: trim, margins and the way the text runs, in twips.
#[derive(Clone)]
struct PageSetup {
    width: u32,
    height: u32,
    top: u32,
    right: u32,
    bottom: u32,
    left: u32,
    /// From the edges of the page to its running head and to its page number.
    header: u32,
    footer: u32,
    is_rtl: bool,
    is_vertical_rl: bool,
    binding: ExportBinding,
}

impl PageSetup {
    fn new(
        layout: &LayoutSpec,
        is_rtl: bool,
        is_vertical_rl: bool,
        binding: ExportBinding,
    ) -> Self {
        let page_twips =
            |mm: f64| ((mm * MM_TO_TWIPS).round() as u32).clamp(1440, MAX_DOCX_PAGE_TWIPS);
        let (width, height) = (
            page_twips(layout.trim_width_mm),
            page_twips(layout.trim_height_mm),
        );
        let margin_twips = |mm: f64, page: u32| {
            ((mm * MM_TO_TWIPS).round() as u32).clamp(144, (page.saturating_sub(720) / 2).max(144))
        };
        let inner = margin_twips(layout.margin_inner_mm, width);
        let outer = margin_twips(layout.margin_outer_mm, width);
        // These are the margins of page 1, which `w:mirrorMargins` swaps on even pages. Page 1 has
        // the spine on its left, or on its right in a book bound on the right, as in print.
        let (left, right) = match binding.side {
            PageDirection::Ltr => (inner, outer),
            PageDirection::Rtl => (outer, inner),
        };
        Self {
            width,
            height,
            top: margin_twips(layout.margin_top_mm, height),
            right,
            bottom: margin_twips(layout.margin_bottom_mm, height),
            left,
            header: 720,
            footer: 720,
            is_rtl,
            is_vertical_rl,
            binding,
        }
    }

    fn text_width(&self) -> u32 {
        self.width.saturating_sub(self.left + self.right)
    }

    fn text_height(&self) -> u32 {
        self.height.saturating_sub(self.top + self.bottom)
    }

    /// The length of a line of the body, which runs down the page in vertical text.
    fn line_length(&self) -> u32 {
        if self.is_vertical_rl {
            self.text_height()
        } else {
            self.text_width()
        }
    }

    /// The room that the lines of a page fill, one after the other.
    fn text_depth(&self) -> u32 {
        if self.is_vertical_rl {
            self.text_width()
        } else {
            self.text_height()
        }
    }

    /// Swaps left and right horizontal margins so `<w:mirrorMargins/>` keeps the inner gutter on
    /// the spine when a section's printed page numbers start on an even number at a physical recto.
    fn swapped_sides(&self) -> Self {
        let mut page = self.clone();
        if !self.is_vertical_rl {
            std::mem::swap(&mut page.left, &mut page.right);
        }
        page
    }

    /// The page of a picture that reaches the edges of the paper. Its lines keep the length they
    /// have on the other pages, with even margins at both ends, so a caption keeps its place on
    /// left and right pages.
    fn bleeding(&self) -> Self {
        let mut page = Self {
            header: 0,
            footer: 0,
            ..self.clone()
        };
        if self.is_vertical_rl {
            (page.left, page.right) = (0, 0);
        } else {
            (page.top, page.bottom) = (0, 0);
            page.left = (self.left + self.right) / 2;
            page.right = self.left + self.right - page.left;
        }
        page
    }

    /// The margins before and after a line of the body.
    fn line_margins(&self) -> (u32, u32) {
        if self.is_vertical_rl {
            (self.top, self.bottom)
        } else {
            (self.left, self.right)
        }
    }

    /// The `w:sectPr` of a section, with its children in the order of ECMA-376 CT_SectPr.
    fn sect_pr_xml(&self, section: &SectionProps) -> String {
        let text_dir_xml = if self.is_vertical_rl {
            "<w:textDirection w:val=\"tbRl\"/>"
        } else {
            ""
        };
        let bidi_xml = if self.is_rtl { "<w:bidi/>" } else { "" };
        let rtl_gutter_xml = match self.binding.side {
            PageDirection::Rtl => "<w:rtlGutter/>",
            PageDirection::Ltr if !self.binding.follows_text => "<w:rtlGutter w:val=\"0\"/>",
            PageDirection::Ltr => "",
        };
        let page_num_type_xml = section
            .page_num_start
            .map(|n| format!("<w:pgNumType w:start=\"{n}\"/>"))
            .unwrap_or_default();
        format!(
            "<w:sectPr>\
               {}{}\
               <w:pgSz w:w=\"{}\" w:h=\"{}\"/>\
               <w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>\
               {page_num_type_xml}\
               {}{}\
               {text_dir_xml}\
               {bidi_xml}\
               {rtl_gutter_xml}\
             </w:sectPr>\n",
            section.margin_refs,
            section.start,
            self.width,
            self.height,
            self.top,
            self.right,
            self.bottom,
            self.left,
            self.header,
            self.footer,
            section.vertical_align,
            section.title_page,
        )
    }
}

/// Exports a literary project as a book-subset styled `.docx` archive.
pub fn export_docx(
    project: &Project,
    args: &ExportManuscriptArgs,
) -> Result<ManuscriptExportResult, SessionError> {
    export_docx_with_budget(project, args, MAX_ARCHIVE_TOTAL_BYTES)
}

fn export_docx_with_budget(
    project: &Project,
    args: &ExportManuscriptArgs,
    max_total_bytes: usize,
) -> Result<ManuscriptExportResult, SessionError> {
    let work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("export_manuscript"))?;
    let modified_utc = resolve_modified_utc(args.modified_utc.as_deref())?;
    let selection = resolve_export_selection(project, work, args)?;

    let title = if selection.title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        selection.title
    };
    let lang = work
        .language_for(selection.layout)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_rtl = is_export_horizontal_rtl(work, selection.layout, lang);
    let is_vertical_rl = work.source_writing_mode == Some(SourceWritingMode::VerticalRl);
    let binding = export_binding(work, selection.layout, is_rtl);
    let ruby_lid = lang.unwrap_or("ja-JP").to_string();
    let body_w_mm = (selection.layout.trim_width_mm
        - selection.layout.margin_inner_mm
        - selection.layout.margin_outer_mm)
        .max(40.0);
    let body_h_mm = (selection.layout.trim_height_mm
        - selection.layout.margin_top_mm
        - selection.layout.margin_bottom_mm)
        .max(40.0);
    let containerized = has_containers(&selection.nodes);

    let mut ctx = DocxBuildCtx {
        work,
        project,
        layout: selection.layout,
        book_layout: args.include_book_layout,
        include_hidden_images: args.include_hidden_images,
        is_rtl,
        ruby_lid,
        body_w_mm,
        body_h_mm,
        body_xml: String::with_capacity(16 * 1024),
        footnotes: Vec::new(),
        media: Vec::new(),
        media_by_asset: HashMap::new(),
        total_bytes_budget: 0,
        max_total_bytes,
        svg_placeholder_rel_id: None,
        svg_placeholder_bytes: None,
        next_rel_num: 5, // rId1=styles, rId2=numbering, rId3=footnotes, rId4=settings
        next_docpr_id: 1,
        hidden_images_omitted: 0,
        webp_transcoded_count: 0,
        svg_compat_count: 0,
        omitted_images: Vec::new(),
        warned_omitted_assets: HashSet::new(),
        unreadable_layout_assets: HashSet::new(),
        ordered_list_nums: Vec::new(),
    };

    let page = PageSetup::new(ctx.layout, is_rtl, is_vertical_rl, binding);
    let frame = if args.include_book_layout {
        ctx.emit_book(&selection.nodes, &title, args, page)?
    } else {
        ctx.emit_nodes(&selection.nodes, 0)?;
        BodyFrame {
            manuscript_media: ctx.media.len(),
            margin_parts: Vec::new(),
            styles: None,
            settings_xml: build_settings_xml(""),
            last_sect_pr_xml: page.sect_pr_xml(&SectionProps::default()),
            parity_warning: None,
        }
    };

    let has_footnotes = !ctx.footnotes.is_empty();
    check_relationship_count(
        &ctx.media,
        ctx.svg_placeholder_rel_id.is_some(),
        has_footnotes,
        &frame.margin_parts,
    )?;
    let content_types = build_content_types_xml(
        &ctx.media,
        ctx.svg_placeholder_bytes.is_some(),
        has_footnotes,
        &frame.margin_parts,
    );
    let root_rels = build_root_rels_xml();
    let core_xml = build_core_xml(&title, &work.metadata.authors, lang, &modified_utc);
    let styles_xml = build_styles_xml(
        ctx.layout,
        lang,
        containerized,
        is_rtl,
        frame.styles.as_ref(),
    );
    let doc_rels = build_doc_rels_xml(
        &ctx.media,
        frame.manuscript_media,
        ctx.svg_placeholder_rel_id.as_deref(),
        has_footnotes,
        &frame.margin_parts,
    );

    let mut zip = BoundedZipWriter::with_limit(max_total_bytes);
    zip.write_deflated("[Content_Types].xml", content_types.as_bytes())?;
    zip.write_deflated("_rels/.rels", root_rels.as_bytes())?;
    zip.write_deflated("docProps/core.xml", core_xml.as_bytes())?;
    zip.write_deflated("word/styles.xml", styles_xml.as_bytes())?;
    let numbering_xml = build_numbering_xml(&ctx.ordered_list_nums);
    zip.write_deflated("word/numbering.xml", numbering_xml.as_bytes())?;
    zip.write_deflated("word/settings.xml", frame.settings_xml.as_bytes())?;
    zip.write_deflated("word/_rels/document.xml.rels", doc_rels.as_bytes())?;
    zip.write_deflated_slices(
        "word/document.xml",
        &[
            DOCUMENT_XML_HEADER.as_bytes(),
            ctx.body_xml.as_bytes(),
            frame.last_sect_pr_xml.as_bytes(),
            DOCUMENT_XML_FOOTER.as_bytes(),
        ],
    )?;
    for part in &frame.margin_parts {
        zip.write_deflated(&format!("word/{}", part.filename), part.xml.as_bytes())?;
    }
    // Release body_xml immediately before building footnotes or writing media.
    ctx.body_xml = String::new();
    if has_footnotes {
        let fn_xml = build_footnotes_xml(
            &ctx.footnotes,
            is_rtl,
            &ctx.ruby_lid,
            &mut ctx.total_bytes_budget,
            ctx.max_total_bytes,
        )?;
        zip.write_deflated("word/footnotes.xml", fn_xml.as_bytes())?;
    }
    if let Some(ref png) = ctx.svg_placeholder_bytes {
        zip.write_stored("word/media/svg-fallback.png", png)?;
    }
    for m in &ctx.media {
        let path = format!("word/media/{}", m.filename);
        if is_already_compressed_mime(m.mime) {
            zip.write_stored(&path, m.bytes.as_ref())?;
        } else {
            zip.write_deflated(&path, m.bytes.as_ref())?;
        }
    }
    let bytes = zip.finish()?;

    let mut structured_warnings = Vec::new();
    if ctx.hidden_images_omitted > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportHiddenImagesOmitted {
                count: ctx.hidden_images_omitted,
            },
        ));
    }
    if ctx.webp_transcoded_count > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportWebpTranscodedToPng {
                count: ctx.webp_transcoded_count,
            },
        ));
    }
    if ctx.svg_compat_count > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::DocxExportSvgCompatibility {
                count: ctx.svg_compat_count,
            },
        ));
    }
    if let Some(first) = frame.parity_warning {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::DocxExportPageNumberParity { first },
        ));
    }
    structured_warnings.extend(ctx.omitted_images);
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    Ok(ManuscriptExportResult {
        format: ExportManuscriptFormat::Docx,
        bytes,
        filename_ext: "docx".to_string(),
        mime_type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            .to_string(),
        hidden_images_omitted: ctx.hidden_images_omitted,
        warnings,
        structured_warnings,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use zip::ZipArchive;

    use super::*;
    use crate::diagnostics::WarningDetail;
    use crate::model::{
        AssetStore, Block, LiteraryNode, NodeId, PageDirection, SourceWritingMode, TextDirection,
        WorkMetadata,
    };

    pub(super) fn make_rgb_image(w: u32, h: u32, fmt: ImageFormat) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgb([(x % 251) as u8, (y % 251) as u8, ((x + y) % 251) as u8]);
        }
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, fmt)
            .expect("encode image");
        out.into_inner()
    }

    fn ppr_child_order_rank(tag: &str) -> Option<usize> {
        const ORDER: &[&str] = &[
            "pStyle",
            "keepNext",
            "keepLines",
            "pageBreakBefore",
            "framePr",
            "widowControl",
            "numPr",
            "suppressLineNumbers",
            "pBdr",
            "shd",
            "tabs",
            "suppressAutoHyphens",
            "kinsoku",
            "wordWrap",
            "overflowPunct",
            "topLinePunct",
            "autoSpaceDE",
            "autoSpaceDN",
            "bidi",
            "adjustRightInd",
            "snapToGrid",
            "spacing",
            "ind",
            "contextualSpacing",
            "mirrorIndents",
            "suppressOverlap",
            "jc",
            "textDirection",
            "textAlignment",
            "textboxTightWrap",
            "outlineLvl",
            "divId",
            "cnfStyle",
            "rPr",
            "sectPr",
            "pPrChange",
        ];
        ORDER.iter().position(|&name| name == tag)
    }

    pub(super) fn assert_strict_ppr_order(xml: &str, part_name: &str) {
        let mut rest = xml;
        while let Some(start) = rest.find("<w:pPr>") {
            let after_open = &rest[start + "<w:pPr>".len()..];
            let end = after_open.find("</w:pPr>").expect("matching </w:pPr>");
            let inner = &after_open[..end];
            let mut last_rank: Option<usize> = None;
            let mut last_tag = "";
            let mut depth = 0usize;
            let bytes = inner.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'<' {
                    let close = inner[i..].find('>').expect("closing >") + i;
                    let raw = inner[i + 1..close].trim();
                    if raw.starts_with('/') {
                        depth = depth.saturating_sub(1);
                    } else {
                        let self_closing = raw.ends_with('/');
                        if depth == 0 {
                            let tag_full = raw
                                .trim_end_matches('/')
                                .split_whitespace()
                                .next()
                                .unwrap_or("");
                            let local = tag_full.rsplit(':').next().unwrap_or(tag_full);
                            let rank = ppr_child_order_rank(local).unwrap_or_else(|| {
                                panic!(
                                    "{part_name}: unexpected CT_PPr child <w:{local}> in {inner}"
                                )
                            });
                            if let Some(prev) = last_rank {
                                assert!(
                                    rank >= prev,
                                    "{part_name}: ECMA-376 CT_PPr order violation: <w:{local}> (rank {rank}) after <w:{last_tag}> (rank {prev}) in {inner}"
                                );
                            }
                            last_rank = Some(rank);
                            last_tag = local;
                        }
                        if !self_closing {
                            depth += 1;
                        }
                    }
                    i = close + 1;
                } else {
                    i += 1;
                }
            }
            rest = &after_open[end + "</w:pPr>".len()..];
        }
    }

    #[test]
    fn docx_writes_preformatted_text_as_one_source_code_paragraph_with_breaks() {
        let lines = ["def run(self):", "    return  1 < 2", "", "  # end"];
        let mut content = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                content.push(Inline::LineBreak);
            }
            if !l.is_empty() {
                content.push(Inline::Text((*l).to_string()));
            }
        }
        let work = Work {
            metadata: WorkMetadata {
                title: "Code".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::Preformatted {
                    content,
                    language: Some("python".into()),
                }],
                children: Vec::new(),
            }],
            next_node_id: Some(2),
            ..Default::default()
        };
        let res = export_docx(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export docx");
        let mut za = ZipArchive::new(Cursor::new(&res.bytes)).unwrap();
        let mut doc_xml = String::new();
        za.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut doc_xml)
            .unwrap();
        let mut styles = String::new();
        za.by_name("word/styles.xml")
            .unwrap()
            .read_to_string(&mut styles)
            .unwrap();
        assert!(styles.contains("w:styleId=\"SourceCode\""), "{styles}");
        let start = doc_xml
            .find("<w:pStyle w:val=\"SourceCode\"/>")
            .expect("code paragraph");
        let para = &doc_xml[start..start + doc_xml[start..].find("</w:p>").unwrap()];
        let runs: Vec<String> = para
            .split("<w:r>")
            .skip(1)
            .map(|run| {
                if run.starts_with("<w:br/>") {
                    "\n".to_string()
                } else {
                    let text = run.split("<w:t xml:space=\"preserve\">").nth(1).unwrap();
                    text[..text.find("</w:t>").unwrap()].to_string()
                }
            })
            .collect();
        let escaped: Vec<String> = lines.iter().map(|l| escape_xml_text(l)).collect();
        assert_eq!(runs.concat(), escaped.join("\n"), "{para}");
        assert_strict_ppr_order(&doc_xml, "word/document.xml");
    }

    #[test]
    fn docx_enforces_ct_ppr_schema_order_tblgrid_style_reset_and_page_clamp() {
        let mut assets = AssetStore::default();
        let png_id = assets.insert(
            "fig.png",
            "image/png",
            make_rgb_image(12, 12, ImageFormat::Png),
        );
        let jpg_a = assets.insert(
            "photo_a.jpg",
            "image/jpg",
            make_rgb_image(10, 10, ImageFormat::Jpeg),
        );
        let jpg_b = assets.insert(
            "photo_b.jpeg",
            "image/jpeg",
            make_rgb_image(10, 10, ImageFormat::Jpeg),
        );

        let work = Work {
            metadata: WorkMetadata {
                title: "Schema Proof".into(),
                authors: vec!["Author A".into(), "Author B".into()],
                language: Some("ar".into()),
                identifier: None,
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Part epigraph prose.".into(),
                )])],
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks: vec![
                        Block::Heading {
                            level: 2,
                            content: vec![Inline::Text("Section Heading".into())],
                            align: Some(TextAlign::Center),
                        },
                        Block::Heading {
                            level: 6,
                            content: vec![Inline::Text("Deep Heading".into())],
                            align: Some(TextAlign::Left),
                        },
                        Block::paragraph(vec![
                            Inline::Text("Body with note".into()),
                            Inline::Footnote(vec![Inline::Text("Note body.".into())]),
                        ]),
                        Block::aligned_paragraph(
                            vec![Inline::Text("***".into())],
                            Some(TextAlign::Center),
                        ),
                        Block::SceneBreak,
                        Block::BlockQuote(vec![Block::aligned_paragraph(
                            vec![Inline::Text("Quoted text.".into())],
                            Some(TextAlign::Right),
                        )]),
                        Block::list(false, vec![vec![Inline::Text("Bullet".into())]]),
                        Block::Table {
                            headers: vec![
                                vec![Inline::Text("H1".into())],
                                vec![Inline::Text("H2".into())],
                                vec![Inline::Text("H3".into())],
                            ],
                            rows: vec![vec![
                                vec![Inline::Text("R1C1".into())],
                                vec![Inline::Text("R1C2".into())],
                                vec![Inline::Text("R1C3".into())],
                            ]],
                        },
                        Block::Image {
                            asset_id: png_id,
                            alt: "Figure".into(),
                            caption: Some("Caption".into()),
                        },
                        Block::Image {
                            asset_id: jpg_a,
                            alt: "Photo A".into(),
                            caption: None,
                        },
                        Block::Image {
                            asset_id: jpg_b,
                            alt: "Photo B".into(),
                            caption: None,
                        },
                    ],
                    children: Vec::new(),
                }],
            }],
            assets,
            source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
            source_page_direction: Some(PageDirection::Rtl),
            ..Default::default()
        };

        let mut project = Project::from_work(work);
        // Oversized trim > 22 in must clamp to 31680 twips.
        project.volumes[0].layout.trim_width_mm = 700.0;
        project.volumes[0].layout.trim_height_mm = 800.0;

        let res = export_docx(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export docx");
        let mut za = ZipArchive::new(Cursor::new(&res.bytes)).expect("open docx zip");

        let mut read_part = |name: &str| -> String {
            let mut s = String::new();
            za.by_name(name)
                .expect(name)
                .read_to_string(&mut s)
                .unwrap();
            s
        };

        let styles_xml = read_part("word/styles.xml");
        let document_xml = read_part("word/document.xml");
        let footnotes_xml = read_part("word/footnotes.xml");
        let core_xml = read_part("docProps/core.xml");
        let content_types_xml = read_part("[Content_Types].xml");

        // Strict CT_PPr child ordering across all three XML parts.
        assert_strict_ppr_order(&styles_xml, "word/styles.xml");
        assert_strict_ppr_order(&document_xml, "word/document.xml");
        assert_strict_ppr_order(&footnotes_xml, "word/footnotes.xml");

        // `<w:tblGrid>` immediately after `</w:tblPr>` with 3 `<w:gridCol>` entries.
        assert!(document_xml.contains("</w:tblPr><w:tblGrid>"));
        assert_eq!(document_xml.matches("<w:gridCol ").count(), 3);

        // Non-body styles reset `firstLine="0"` and image paragraphs use `QuireFigure`.
        assert!(styles_xml.contains("w:styleId=\"QuireFigure\""));
        assert!(styles_xml.contains("w:styleId=\"QuireTableCell\""));
        assert!(document_xml.contains("<w:pStyle w:val=\"QuireFigure\"/>"));
        assert!(document_xml.contains("<w:pStyle w:val=\"QuireTableCell\"/>"));

        // Single `<dc:creator>` joined with `"; "`.
        assert_eq!(core_xml.matches("<dc:creator>").count(), 1);
        assert!(core_xml.contains("<dc:creator>Author A; Author B</dc:creator>"));

        // Deduplicated lowercase `Extension="jpg"` in `[Content_Types].xml`.
        assert_eq!(content_types_xml.matches("Extension=\"jpg\"").count(), 1);

        // Clamped page size <= 31680 twips.
        assert!(document_xml.contains("<w:pgSz w:w=\"31680\" w:h=\"31680\"/>"));

        // Container's own epigraph prose preserved in document.xml before child chapter.
        let part_pos = document_xml.find("Part I").unwrap();
        let epi_pos = document_xml.find("Part epigraph prose.").unwrap();
        let ch_pos = document_xml.find("Chapter 1").unwrap();
        assert!(part_pos < epi_pos && epi_pos < ch_pos);
    }

    #[test]
    fn docx_preserves_oversized_image_aspect_after_inspection() {
        use base64::Engine;
        let mut gif = base64::engine::general_purpose::STANDARD
            .decode("R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
            .unwrap();
        // A 1 px frame on an oversized portrait canvas.
        gif[6..8].copy_from_slice(&8000u16.to_le_bytes());
        let mut assets = AssetStore::default();
        let id = assets.insert("scan.gif", "image/gif", gif);
        assert!(assets.get(&id).unwrap().cached_intrinsic_dims().is_err());
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Scan".into(),
                blocks: vec![Block::Image {
                    asset_id: id,
                    alt: "Portrait".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let result = export_docx(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .unwrap();
        let mut zip = ZipArchive::new(Cursor::new(result.bytes)).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let extent = doc
            .descendants()
            .find(|n| n.tag_name().name() == "extent")
            .unwrap();
        let measure = |axis: &str| extent.attribute(axis).unwrap().parse::<f64>().unwrap();
        assert!((measure("cx") / measure("cy") - 8.0 / 9.0).abs() < 1e-5);
    }

    #[test]
    fn docx_register_image_aborts_immediately_on_budget_and_skips_corrupt_or_missing_assets() {
        // 1. Cumulative media budget enforced inside `register_image`.
        let webp_a = make_rgb_image(48, 48, ImageFormat::WebP);
        let webp_b = make_rgb_image(48, 48, ImageFormat::WebP);
        let mut assets = AssetStore::default();
        let id_a = assets.insert("a.webp", "image/webp", webp_a);
        let id_b = assets.insert("b.webp", "image/webp", webp_b);
        let work = Work {
            metadata: WorkMetadata {
                title: "Budget Guard".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: id_a,
                        alt: "A".into(),
                        caption: None,
                    },
                    Block::Image {
                        asset_id: id_b,
                        alt: "B".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let err = export_docx_with_budget(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
            128,
        )
        .expect_err("must abort immediately with ProjectArchiveFull when budget exceeded");
        assert!(matches!(err, SessionError::ProjectArchiveFull { .. }));

        // 2. Corrupt WebP and missing asset emit structured warnings and skip cleanly.
        let mut bad_assets = AssetStore::default();
        let bad_webp = bad_assets.insert(
            "corrupt.webp",
            "image/webp",
            b"RIFF\x10\x00\x00\x00WEBPVP8 \x00\x00\x00\x00".to_vec(),
        );
        let good_png = bad_assets.insert(
            "good.png",
            "image/png",
            make_rgb_image(8, 8, ImageFormat::Png),
        );
        let work2 = Work {
            metadata: WorkMetadata {
                title: "Corrupt Media".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: bad_webp,
                        alt: "Broken".into(),
                        caption: None,
                    },
                    Block::Image {
                        asset_id: AssetId("missing.png".into()),
                        alt: "Missing".into(),
                        caption: None,
                    },
                    Block::Image {
                        asset_id: good_png,
                        alt: "Good".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            }],
            assets: bad_assets,
            ..Default::default()
        };
        let res = export_docx(
            &Project::from_work(work2),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("corrupt WebP and missing asset must warn and skip, not abort export");
        assert!(res.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "corrupt.webp"
        )));
        assert!(res.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "missing.png"
        )));
    }

    #[test]
    fn docx_aborts_immediately_when_body_xml_or_footnotes_exceed_budget() {
        let blocks: Vec<Block> = (0..64)
            .map(|i| {
                Block::paragraph(vec![
                    Inline::Text(format!("Paragraph {i}: {}", "word ".repeat(30))),
                    Inline::Footnote(vec![Inline::Text(format!(
                        "Footnote {i}: {}",
                        "detail ".repeat(20)
                    ))]),
                ])
            })
            .collect();
        let work = Work {
            metadata: WorkMetadata {
                title: "Budget XML Test".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks,
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let project = Project::from_work(work);

        // Tight cap trips incrementally during body_xml emission before ZIP write.
        let err = export_docx_with_budget(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
            2048,
        )
        .expect_err("body_xml exceeding budget must abort immediately");
        assert!(matches!(err, SessionError::ProjectArchiveFull { .. }));

        // Footnote-heavy single paragraph trips incrementally inside build_footnotes_xml.
        let fn_work = Work {
            metadata: WorkMetadata {
                title: "Footnote Budget Test".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(
                    (0..40)
                        .map(|i| {
                            Inline::Footnote(vec![Inline::Text(format!(
                                "Note {i}: {}",
                                "note ".repeat(30)
                            ))])
                        })
                        .collect(),
                )],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let fn_err = export_docx_with_budget(
            &Project::from_work(fn_work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
            6_000,
        )
        .expect_err("footnotes_xml exceeding budget must abort immediately");
        assert!(matches!(fn_err, SessionError::ProjectArchiveFull { .. }));
    }

    #[test]
    fn docx_deep_tree_defines_quire_heading2_and_3_and_all_referenced_styles() {
        // 5 nested containers (depth 0..4) + leaf chapter (depth 5, chapter_heading_level = 6)
        // forces level 2..=6 subheadings to emit QuireHeading2..=QuireHeading6.
        let leaf = LiteraryNode {
            id: NodeId(6),
            kind: NodeKind::Chapter,
            title: "Deep Chapter".into(),
            blocks: (2u8..=6)
                .map(|lvl| Block::Heading {
                    level: lvl,
                    content: vec![Inline::Text(format!("Heading Level {lvl}"))],
                    align: None,
                })
                .collect(),
            children: Vec::new(),
        };
        let mut node = leaf;
        for id in (1u32..=5).rev() {
            node = LiteraryNode {
                id: NodeId(id),
                kind: match id {
                    1 => NodeKind::Book,
                    2 => NodeKind::Volume,
                    _ => NodeKind::Part,
                },
                title: format!("Container {id}"),
                blocks: Vec::new(),
                children: vec![node],
            };
        }
        let mut project = Project::from_work(Work {
            metadata: WorkMetadata {
                title: "Deep Tree DOCX".into(),
                language: Some("en".into()),
                ..Default::default()
            },
            tree: vec![node],
            ..Default::default()
        });
        // Also verify active layout text_direction=Rtl propagates into DOCX even with untagged work.
        project.volumes[0].layout.text_direction = TextDirection::Rtl;

        let res = export_docx(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export deep docx");
        let mut za = ZipArchive::new(Cursor::new(&res.bytes)).expect("open docx");
        let mut doc_xml = String::new();
        za.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut doc_xml)
            .unwrap();
        let mut styles_xml = String::new();
        za.by_name("word/styles.xml")
            .unwrap()
            .read_to_string(&mut styles_xml)
            .unwrap();

        assert_strict_ppr_order(&doc_xml, "word/document.xml");
        assert_strict_ppr_order(&styles_xml, "word/styles.xml");
        assert!(
            doc_xml.contains("<w:bidi/>"),
            "layout text_direction=Rtl must emit bidi"
        );

        for lvl in 2..=6 {
            let sid = format!("QuireHeading{lvl}");
            assert!(
                doc_xml.contains(&format!("w:pStyle w:val=\"{sid}\"")),
                "expected {sid} in document.xml"
            );
            assert!(
                styles_xml.contains(&format!("w:styleId=\"{sid}\"")),
                "expected {sid} defined in styles.xml"
            );
        }

        // Verify EVERY w:pStyle referenced in document.xml exists in styles.xml.
        let mut rest = doc_xml.as_str();
        while let Some(pos) = rest.find("w:pStyle w:val=\"") {
            let after = &rest[pos + "w:pStyle w:val=\"".len()..];
            let end = after.find('"').expect("closing quote");
            let sid = &after[..end];
            assert!(
                styles_xml.contains(&format!("w:styleId=\"{sid}\"")),
                "undefined paragraph style '{sid}' referenced in word/document.xml"
            );
            rest = &after[end + 1..];
        }
    }

    pub(super) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    /// Every part of an exported book, by its name in the package.
    fn export_parts(project: &Project) -> BTreeMap<String, Vec<u8>> {
        let args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        export_parts_with(project, &args)
    }

    pub(super) fn export_parts_with(
        project: &Project,
        args: &ExportManuscriptArgs,
    ) -> BTreeMap<String, Vec<u8>> {
        let res = export_docx(project, args).expect("export docx");
        let mut za = ZipArchive::new(Cursor::new(res.bytes)).expect("open docx");
        (0..za.len())
            .map(|i| {
                let mut part = za.by_index(i).expect("zip entry");
                let mut bytes = Vec::new();
                part.read_to_end(&mut bytes).expect("read part");
                (part.name().expect("entry name").into_owned(), bytes)
            })
            .collect()
    }

    pub(super) fn part<'a>(
        parts: &'a BTreeMap<String, Vec<u8>>,
        name: &str,
    ) -> roxmltree::Document<'a> {
        let bytes = parts.get(name).unwrap_or_else(|| panic!("no {name}"));
        roxmltree::Document::parse(std::str::from_utf8(bytes).expect("UTF-8 part"))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    pub(super) fn w_child<'a, 'i>(
        node: roxmltree::Node<'a, 'i>,
        tag: &str,
    ) -> Option<roxmltree::Node<'a, 'i>> {
        node.children().find(|n| n.has_tag_name((W, tag)))
    }

    pub(super) fn w_val<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
        w_child(node, tag)?.attribute((W, "val"))
    }

    /// What a paragraph says, and the style that sets it.
    fn paragraphs<'a>(xml: &'a roxmltree::Document<'_>) -> Vec<(String, &'a str)> {
        xml.descendants()
            .filter(|n| n.has_tag_name((W, "p")))
            .map(|p| {
                let words = p
                    .descendants()
                    .filter(|n| n.has_tag_name((W, "t")))
                    .filter_map(|n| n.text())
                    .collect();
                let style_id = w_child(p, "pPr").and_then(|pr| w_val(pr, "pStyle"));
                (words, style_id.unwrap_or("Normal"))
            })
            .collect()
    }

    pub(super) fn style<'a, 'i>(
        styles: &'a roxmltree::Document<'i>,
        style_id: &str,
    ) -> roxmltree::Node<'a, 'i> {
        styles
            .descendants()
            .find(|n| n.has_tag_name((W, "style")) && n.attribute((W, "styleId")) == Some(style_id))
            .unwrap_or_else(|| panic!("style {style_id} is not defined"))
    }

    pub(super) fn text(s: &str) -> Vec<Inline> {
        vec![Inline::Text(s.into())]
    }

    pub(super) fn node(
        id: u32,
        kind: NodeKind,
        blocks: Vec<Block>,
        children: Vec<LiteraryNode>,
    ) -> LiteraryNode {
        LiteraryNode {
            id: NodeId(id),
            kind,
            title: format!("Title: {id}"),
            blocks,
            children,
        }
    }

    /// One block of every kind an export writes. Its text starts with the role print gives it.
    fn blocks_of_every_kind(assets: &mut AssetStore) -> Vec<Block> {
        let picture = assets.insert(
            "figure.png",
            "image/png",
            make_rgb_image(12, 12, ImageFormat::Png),
        );
        let mut blocks: Vec<Block> = (2..=6)
            .map(|level| Block::Heading {
                level,
                content: text("Subheading: inside a chapter"),
                align: None,
            })
            .collect();
        blocks.extend([
            Block::paragraph(vec![
                Inline::Text("Body: prose".into()),
                Inline::Footnote(text("Body: a note")),
            ]),
            Block::aligned_paragraph(text("Body: centred"), Some(TextAlign::Center)),
            Block::SceneBreak,
            Block::BlockQuote(vec![Block::paragraph(text("Body: quoted"))]),
            Block::Preformatted {
                content: text("Code: listing"),
                language: None,
            },
            Block::list(true, vec![text("Body: first item")]),
            Block::Table {
                headers: vec![text("Body: header")],
                rows: vec![vec![text("Body: cell")]],
            },
            Block::Image {
                asset_id: picture,
                alt: "A figure".into(),
                caption: Some("Body: caption".into()),
            },
        ]);
        blocks
    }

    /// A book without containers and one nested as deep as the title styles go, whose containers
    /// hold text of their own.
    pub(super) fn flat_and_nested_books() -> [Project; 2] {
        let book = |tree: Vec<LiteraryNode>, assets: AssetStore| {
            Project::from_work(Work {
                tree,
                assets,
                ..Default::default()
            })
        };
        let mut assets = AssetStore::default();
        let flat = [
            NodeKind::FrontMatter,
            NodeKind::Chapter,
            NodeKind::BackMatter,
        ]
        .into_iter()
        .zip(1..)
        .map(|(kind, id)| node(id, kind, blocks_of_every_kind(&mut assets), Vec::new()))
        .collect();
        let flat = book(flat, assets);

        let mut assets = AssetStore::default();
        let mut nested = node(
            4,
            NodeKind::Chapter,
            blocks_of_every_kind(&mut assets),
            Vec::new(),
        );
        for (id, kind) in [
            (3, NodeKind::Part),
            (2, NodeKind::Volume),
            (1, NodeKind::Book),
        ] {
            nested = node(id, kind, blocks_of_every_kind(&mut assets), vec![nested]);
        }
        [flat, book(vec![nested], assets)]
    }

    #[test]
    fn docx_package_types_and_relates_each_part_for_what_it_is() {
        let mut svg_assets = AssetStore::default();
        let svg = svg_assets.insert(
            "ornament.svg",
            "image/svg+xml",
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#.to_vec(),
        );
        let drawing = Block::Image {
            asset_id: svg,
            alt: "Ornament".into(),
            caption: None,
        };
        let with_svg = Project::from_work(Work {
            tree: vec![node(1, NodeKind::Chapter, vec![drawing], Vec::new())],
            assets: svg_assets,
            ..Default::default()
        });
        let prose = vec![Block::paragraph(text("Only prose."))];
        let plain = Project::from_work(Work {
            tree: vec![node(1, NodeKind::Chapter, prose, Vec::new())],
            ..Default::default()
        });
        let [flat, nested] = flat_and_nested_books();

        for (project, include_book_layout) in [plain, with_svg, flat, nested]
            .into_iter()
            .flat_map(|project| [(project.clone(), false), (project, true)])
        {
            let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
            args.include_book_layout = include_book_layout;
            let parts = export_parts_with(&project, &args);
            let types = part(&parts, "[Content_Types].xml");
            let types: Vec<(&str, &str)> = types
                .root_element()
                .children()
                .filter(roxmltree::Node::is_element)
                .map(|n| {
                    let covers = n.attribute("PartName").or(n.attribute("Extension"));
                    let content_type = n.attribute("ContentType");
                    (covers.expect("coverage"), content_type.expect("type"))
                })
                .collect();
            let rels = part(&parts, "word/_rels/document.xml.rels");
            let rels: Vec<[&str; 3]> = rels
                .root_element()
                .children()
                .filter(roxmltree::Node::is_element)
                .map(|n| ["Id", "Type", "Target"].map(|name| n.attribute(name).expect(name)))
                .collect();

            let covered: HashSet<&str> = types.iter().map(|(covers, _)| *covers).collect();
            assert_eq!(covered.len(), types.len(), "typed twice: {types:?}");
            let ids: HashSet<&str> = rels.iter().map(|[id, ..]| *id).collect();
            assert_eq!(ids.len(), rels.len(), "id used twice: {rels:?}");
            for name in covered.iter().filter_map(|covers| covers.strip_prefix('/')) {
                assert!(parts.contains_key(name), "typed but absent: {name}");
            }
            for [_, _, target] in &rels {
                let name = format!("word/{target}");
                assert!(parts.contains_key(&name), "related but absent: {name}");
            }

            for target in parts.keys().filter_map(|name| name.strip_prefix("word/")) {
                if target == "document.xml" || target.starts_with("_rels/") {
                    continue;
                }
                let (covers, kind, expected_type) = match target.strip_suffix(".xml") {
                    Some(stem) => {
                        let kind = stem.trim_end_matches(|c: char| c.is_ascii_digit());
                        (
                            format!("/word/{target}"),
                            kind,
                            format!(
                                "application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"
                            ),
                        )
                    }
                    None => (
                        target.rsplit('.').next().unwrap_or_default().to_string(),
                        "image",
                        "image/".to_string(),
                    ),
                };
                let content_type = types.iter().find(|(c, _)| *c == covers).map(|(_, t)| *t);
                assert!(
                    content_type.is_some_and(|t| t.starts_with(&expected_type)),
                    "{target}: {content_type:?}"
                );
                let related: Vec<&str> = rels
                    .iter()
                    .filter(|[_, _, t]| *t == target)
                    .map(|[_, rel_type, _]| *rel_type)
                    .collect();
                let expected_rel = format!(
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}"
                );
                assert_eq!(related, [expected_rel], "{target}");
            }
        }
    }

    #[test]
    fn docx_puts_the_inner_margin_at_the_spine_and_mirrors_it() {
        for (binding, spine, edge) in [
            (PageDirection::Ltr, "left", "right"),
            (PageDirection::Rtl, "right", "left"),
        ] {
            let [mut project, _] = flat_and_nested_books();
            let layout = &mut project.volumes[0].layout;
            layout.page_direction = binding;
            layout.margin_inner_mm = 30.0;
            layout.margin_outer_mm = 12.0;
            let parts = export_parts(&project);

            let document = part(&parts, "word/document.xml");
            let margins = document
                .descendants()
                .find(|n| n.has_tag_name((W, "pgMar")))
                .expect("w:pgMar");
            assert_eq!(margins.attribute((W, spine)), Some("1701"), "{binding:?}");
            assert_eq!(margins.attribute((W, edge)), Some("680"), "{binding:?}");

            let settings = part(&parts, "word/settings.xml");
            assert!(settings.root_element().has_tag_name((W, "settings")));
            let mirror = w_child(settings.root_element(), "mirrorMargins").expect("mirrorMargins");
            assert_eq!(
                mirror.attribute((W, "val")),
                None,
                "present without a value is on"
            );
        }
    }

    /// The page direction says on which side the spine is. How the text runs is its own setting.
    #[test]
    fn docx_binding_changes_the_section_and_not_how_the_text_runs() {
        /// The parts of the file without the section properties, and those.
        fn export(project: &Project) -> (BTreeMap<String, Vec<u8>>, String) {
            const SECTION: &[u8] = b"<w:sectPr>";
            let mut parts = export_parts(project);
            let document = parts.get_mut("word/document.xml").expect("document");
            let start = document.windows(SECTION.len()).position(|w| w == SECTION);
            let section = document.split_off(start.expect("section"));
            (parts, String::from_utf8(section).expect("UTF-8"))
        }
        for mut left_bound in flat_and_nested_books() {
            for language in [None, Some("en"), Some("ja")] {
                for text_direction in [TextDirection::Ltr, TextDirection::Rtl] {
                    let from_the_right = text_direction == TextDirection::Rtl;
                    let context = format!("{language:?} {text_direction:?}");
                    let work = left_bound.work_mut().expect("manuscript");
                    work.metadata.language = language.map(str::to_string);
                    left_bound.volumes[0].layout.text_direction = text_direction;
                    let (left_parts, left_section) = export(&left_bound);
                    let document = String::from_utf8_lossy(&left_parts["word/document.xml"]);
                    for mark in ["<w:bidi/>", "<w:rtl/>"] {
                        assert_eq!(document.contains(mark), from_the_right, "{context} {mark}");
                    }

                    // The layout has the last word, whatever the file that the book came from says.
                    let mut rebound = left_bound.clone();
                    let work = rebound.work_mut().expect("manuscript");
                    work.source_page_direction = Some(PageDirection::Rtl);
                    let (rebound_parts, rebound_section) = export(&rebound);
                    assert!(rebound_parts == left_parts, "{context}");
                    assert_eq!(rebound_section, left_section, "{context}");

                    let mut by_layout = left_bound.clone();
                    by_layout.volumes[0].layout.page_direction = PageDirection::Rtl;
                    rebound.volumes[0].layout.page_direction = PageDirection::Rtl;
                    for right_bound in [by_layout, rebound] {
                        let (right_parts, right_section) = export(&right_bound);
                        assert!(right_parts == left_parts, "{context}");
                        for section in [&left_section, &right_section] {
                            assert_eq!(section.contains("<w:bidi/>"), from_the_right, "{context}");
                            assert!(!section.contains("<w:textDirection"), "{context}");
                        }
                        assert!(right_section.contains("<w:rtlGutter/>"), "{context}");
                    }
                }
            }
        }
    }

    #[test]
    fn docx_sets_every_paragraph_in_the_font_print_gives_it() {
        /// The family a style ends up with, through its bases and the document defaults.
        fn family<'a>(styles: &'a roxmltree::Document<'_>, style_id: &str) -> Option<&'a str> {
            let read = |owner: roxmltree::Node<'a, '_>| {
                let run = w_child(owner, "rPr")?;
                let fonts = w_child(run, "rFonts")?;
                assert_eq!(
                    run.first_element_child(),
                    Some(fonts),
                    "CT_RPr puts w:rFonts first"
                );
                let ascii = fonts.attribute((W, "ascii"));
                for script in ["hAnsi", "cs", "eastAsia"] {
                    assert_eq!(fonts.attribute((W, script)), ascii, "{script}");
                }
                ascii
            };
            let mut current = style(styles, style_id);
            loop {
                if let Some(found) = read(current) {
                    return Some(found);
                }
                match w_val(current, "basedOn") {
                    Some(base) => current = style(styles, base),
                    None => break,
                }
            }
            read(
                styles
                    .descendants()
                    .find(|n| n.has_tag_name((W, "rPrDefault")))?,
            )
        }

        let too_long = "A Family Name Longer Than Word Takes";
        for (body, heading, mono) in [
            (
                "Body & <Sons>",
                Some("Display \"Cut\""),
                Some("Typist's Mono"),
            ),
            (" Padded ", Some(" Display "), Some(" Mono ")),
            ("Body", None, None),
            ("Body", Some("  "), Some("")),
            ("", Some("Display"), None),
            ("Body", Some(too_long), Some(too_long)),
        ] {
            let usable =
                |name: &'static str| Some(name.trim()).filter(|n| !n.is_empty() && *n != too_long);
            let body_font = usable(body);
            let title_font = heading.and_then(usable).or(body_font);
            let code_font = mono.and_then(usable).or(body_font);
            for mut project in flat_and_nested_books() {
                let layout = &mut project.volumes[0].layout;
                layout.font_family = body.into();
                layout.chapter_heading_font = heading.map(Into::into);
                layout.monospace_font = mono.map(Into::into);
                let parts = export_parts(&project);
                let styles = part(&parts, "word/styles.xml");

                let mut roles = HashSet::new();
                for name in ["word/document.xml", "word/footnotes.xml"] {
                    let xml = part(&parts, name);
                    for (words, style_id) in paragraphs(&xml) {
                        let Some((role, _)) = words.trim().split_once(':') else {
                            continue;
                        };
                        let expected = match role {
                            "Title" => title_font,
                            "Code" => code_font,
                            _ => body_font,
                        };
                        assert_eq!(family(&styles, style_id), expected, "{words} ({style_id})");
                        roles.insert(role.to_string());
                    }
                }
                assert_eq!(roles.len(), 4, "every role was written: {roles:?}");
                // A chapter added in Word with its own first heading style reads as a title.
                assert_eq!(family(&styles, "Heading1"), title_font);
            }
        }
    }

    #[test]
    fn docx_font_names_stay_within_what_word_accepts() {
        let longest = "x".repeat(MAX_DOCX_FONT_NAME_CHARS);
        assert!(run_fonts_xml(&longest).contains(&longest));
        // The limit counts UTF-16 units, so a character outside the BMP takes two.
        let astral = "\u{1d11e}".repeat(MAX_DOCX_FONT_NAME_CHARS / 2 + 1);
        for refused in ["", " \t ", "\u{1}", &format!("{longest}x"), &astral] {
            assert_eq!(run_fonts_xml(refused), "", "{refused:?}");
        }
    }

    #[test]
    fn docx_prose_keeps_the_books_leading_with_no_gap_between_paragraphs() {
        let bound = BOUNDS.layout.leading_pt;
        for (leading_pt, points) in [
            (bound.min, bound.min),
            (13.5, 13.5),
            (16.25, 16.25),
            (bound.max, bound.max),
            (0.0, bound.min),
            (1.0e9, bound.max),
            (f64::NAN, bound.default),
            (f64::INFINITY, bound.default),
        ] {
            for widow_orphan_control in [true, false] {
                let layout = LayoutSpec {
                    leading_pt,
                    widow_orphan_control,
                    ..LayoutSpec::default()
                };
                let xml = build_styles_xml(&layout, None, false, false, None);
                assert_strict_ppr_order(&xml, "word/styles.xml");
                let styles = roxmltree::Document::parse(&xml).expect("styles.xml");
                let normal = w_child(style(&styles, "Normal"), "pPr").expect("Normal w:pPr");

                let spacing = w_child(normal, "spacing").expect("Normal w:spacing");
                let twips = ((points * 20.0).round() as u32).to_string();
                assert_eq!(spacing.attribute((W, "line")), Some(twips.as_str()));
                assert_eq!(spacing.attribute((W, "lineRule")), Some("atLeast"));
                assert_eq!(spacing.attribute((W, "after")), Some("0"));
                assert_eq!(spacing.attribute((W, "before")), None);

                let widow = w_child(normal, "widowControl").expect("Normal w:widowControl");
                let expected = (!widow_orphan_control).then_some("0");
                assert_eq!(widow.attribute((W, "val")), expected);

                // Leading belongs to body type: smaller notes and captions keep single spacing.
                for small in ["FootnoteText", "Caption"] {
                    let own = w_child(style(&styles, small), "pPr")
                        .and_then(|p| w_child(p, "spacing"))
                        .expect("own w:spacing");
                    assert_eq!(own.attribute((W, "line")), Some("240"), "{small}");
                    assert_eq!(own.attribute((W, "lineRule")), Some("auto"), "{small}");
                }
            }
        }
    }

    #[test]
    fn docx_scene_breaks_show_the_books_glyph() {
        for (glyph, shown) in [
            ("* * *", "* * *"),
            (" \u{2766} ", "\u{2766}"),
            ("\u{a7}", "\u{a7}"),
            ("~ <&> ~", "~ <&> ~"),
            ("", "* * *"),
            (" \u{a0}\t", "* * *"),
            ("\u{1}\u{2}", "* * *"),
        ] {
            let [mut project, _] = flat_and_nested_books();
            project.volumes[0].layout.scene_break_glyph = glyph.into();
            let parts = export_parts(&project);
            let document = part(&parts, "word/document.xml");
            let breaks: Vec<String> = paragraphs(&document)
                .into_iter()
                .filter(|(_, style_id)| *style_id == "QuireSceneBreak")
                .map(|(words, _)| words)
                .collect();
            assert_eq!(breaks, [shown; 3], "{glyph:?}");
        }
    }
}
