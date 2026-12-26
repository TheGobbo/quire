use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, Stream};

use crate::model::bounds::PRINT_OFFSET_MAX_MM;
use crate::model::{FlipEdge, ImpositionSpec, QUIRE_VERSION};
use crate::pdf::ImposeError;
use crate::pdf::preferences::{PrintFile, record_settings, signed_mm};

use super::MM_TO_PT;

/// Generates a 1-sheet (2-page: Front + Back) duplex alignment calibration PDF.
///
/// Print duplex with your normal settings. Fold the sheet both ways and read where each
/// crease crosses the front's fold rulers to correct `print_offset_x_mm` and
/// `print_offset_y_mm`. Hold it to a light and read the back's 0.5 mm ticks to correct
/// `back_offset_x_mm` and `back_offset_y_mm`. The front prints the offsets the sheet was
/// made with, and the file records them in its document information.
pub fn generate_calibration_sheet_pdf(spec: &ImpositionSpec) -> Result<Vec<u8>, ImposeError> {
    let mut doc = Document::with_version("1.5");
    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;

    // Built-in standard PDF Type1 Helvetica (zero external font bytes needed).
    let mut fonts = Dictionary::new();
    for (name, base) in [("F1", "Helvetica"), ("F2", "Helvetica-Bold")] {
        let mut font_dict = Dictionary::new();
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(base.as_bytes().to_vec()));
        fonts.set(name, Object::Reference(doc.add_object(font_dict)));
    }
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));
    let resources_id = doc.add_object(Object::Dictionary(resources));

    let pages_root_id = doc.new_object_id();
    let front_ops = build_calibration_side_ops(spec, false, sheet_w, sheet_h);
    let back_ops = build_calibration_side_ops(spec, true, sheet_w, sheet_h);

    let mut page_ids = Vec::with_capacity(2);
    for ops in [front_ops, back_ops] {
        let mut st = Stream::new(Dictionary::new(), ops.into_bytes());
        let _ = st.compress();
        let content_id = doc.add_object(Object::Stream(st));

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_root_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(sheet_w as f32),
                Object::Real(sheet_h as f32),
            ]),
        );
        page.set("Resources", Object::Reference(resources_id));
        page.set("Contents", Object::Reference(content_id));
        page_ids.push(doc.add_object(Object::Dictionary(page)));
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(page_ids.into_iter().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(2));
    doc.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    catalog.set(
        "ViewerPreferences",
        // The targets register against each other on one sheet, even during a fronts-only run.
        crate::pdf::preferences::for_print(Some(spec.flip_edge), Some(spec.page_direction)),
    );
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    record_settings(&mut doc, spec, &PrintFile::Calibration);

    let mut out = Vec::with_capacity(8192);
    doc.save_to(&mut out)?;
    Ok(out)
}

// Every word the sheet prints. Helvetica here is a standard Type1 font
// without embedding, and `pdf_escape_literal` replaces anything but ASCII.
const FRONT_WEDGE_LABEL: &str = "FRONT TOP-LEFT";
const BACK_WEDGE_LABEL: &str = "BACK: MUST OVERLAP FRONT WEDGE";
const FRONT_HINTS: &[&str] = &[
    "Print at 100% (actual size), never Fit to page (scaling shifts folds).",
    "Edge ticks (1 mm): the first that prints is your printer's margin.",
    "1 Fold both ways, read the creases: Image shift X, Y.",
    "2 Hold to light: Back X, Y.",
    "Add each reading to the value you have.",
    "Refold a reprint for Image shift. Light: Back only.",
];
const BACK_HINTS: &[&str] = &[
    "Hold to light with the back upright.",
    "Read the residual offset on BACK X and BACK Y (0.5 mm).",
    "ADD it to your current Back X and Y.",
    "Corners (1 mm): opposite = skew, symmetric = shrink.",
];

const TITLE_SEPARATOR: &str = "  |  ";

/// The instructions of one face and, on the front, a last line of its own naming
/// every offset the sheet was made with, so a sheet from a series says which one it is.
fn side_hints(spec: &ImpositionSpec, is_back: bool) -> (&'static [&'static str], Option<String>) {
    if is_back {
        return (BACK_HINTS, None);
    }
    let made_with = format!(
        "Made with Image shift X {}, Y {}; Back X {}, Y {} mm.",
        signed_mm(spec.print_offset_x_mm),
        signed_mm(spec.print_offset_y_mm),
        signed_mm(spec.back_offset_x_mm),
        signed_mm(spec.back_offset_y_mm)
    );
    (FRONT_HINTS, Some(made_with))
}

/// The size of the printed frame, so a ruler can prove the sheet printed at actual size.
fn frame_label(width: f64, height: f64) -> String {
    format!(
        "Measure the frame: {:.1} x {:.1} mm.",
        width / MM,
        height / MM
    )
}

/// Packs `lines` into rows of `size` pt text no wider than `width`, keeping
/// their order and each line whole.
fn fill_rows<'a>(lines: impl IntoIterator<Item = &'a str>, size: f64, width: f64) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for line in lines {
        match rows.last_mut() {
            Some(row) if text_width(&format!("{row} {line}"), size) <= width => {
                row.push(' ');
                row.push_str(line);
            }
            _ => rows.push(line.to_owned()),
        }
    }
    rows
}

fn side_title(spec: &ImpositionSpec, is_back: bool) -> String {
    if is_back {
        return format!(
            "QUIRE {QUIRE_VERSION}{TITLE_SEPARATOR}BACK{TITLE_SEPARATOR}X {} mm   Y {} mm",
            signed_mm(spec.back_offset_x_mm),
            signed_mm(spec.back_offset_y_mm)
        );
    }
    let flip = match spec.flip_edge {
        FlipEdge::ShortEdge => "SHORT-EDGE DUPLEX",
        FlipEdge::LongEdge => "LONG-EDGE DUPLEX",
    };
    format!(
        "QUIRE {QUIRE_VERSION} CALIBRATION{TITLE_SEPARATOR}{flip}{TITLE_SEPARATOR}IMAGE SHIFT X {}   Y {} mm",
        signed_mm(spec.print_offset_x_mm),
        signed_mm(spec.print_offset_y_mm)
    )
}

/// Sheet sides closer than this read as equal, so the sheet has no long edge.
const SQUARE_TOLERANCE_MM: f64 = 1.0;

/// The two caption lines of a fold ruler. Folding the side edges together
/// creases the vertical middle, which the image shift X ruler crosses. Square
/// stock has no long or short edge, so its captions name the direction.
fn fold_caption(vertical_crease: bool, sheet_w_mm: f64, sheet_h_mm: f64) -> [&'static str; 2] {
    let field = if vertical_crease {
        "IMAGE SHIFT X"
    } else {
        "IMAGE SHIFT Y"
    };
    let fold = if (sheet_w_mm - sheet_h_mm).abs() < SQUARE_TOLERANCE_MM {
        if vertical_crease {
            "FOLD IN HALF, SIDE TO SIDE:"
        } else {
            "FOLD IN HALF, TOP TO BOTTOM:"
        }
    } else if vertical_crease == (sheet_w_mm > sheet_h_mm) {
        "FOLD SHORT EDGES TOGETHER:"
    } else {
        "FOLD LONG EDGES TOGETHER:"
    };
    [fold, field]
}

/// Advance widths of standard Helvetica for ASCII 32..=126, in 1/1000 em.
const HELVETICA_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 222, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 222, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
/// Helvetica's cap height, as a fraction of the font size.
const CAP_HEIGHT: f64 = 0.718;

/// The width of the longest of `lines` at 1 pt.
fn widest_line(lines: &[&str]) -> f64 {
    lines
        .iter()
        .map(|line| text_width(line, 1.0))
        .fold(0.0, f64::max)
}

fn text_width(text: &str, size: f64) -> f64 {
    let units: u32 = text
        .bytes()
        .map(|b| u32::from(HELVETICA_WIDTHS[usize::from(b.clamp(32, 126) - 32)]))
        .sum();
    f64::from(units) * size / 1000.0
}

const RULER_CLEARANCE: f64 = 32.0 * MM_TO_PT;

// Intersect the visible parts of both faces in the back's upright frame,
// where the front's drawing is shifted by `front` and the back's by `back`.
// The faces overlap by the length less the back offset: at least 75 mm
// (100 mm stock, 25 mm offset). Keep a 64 mm frame for the ruler and text
// bands, leaving at least 5.5 mm at each edge of either face.
fn registration_span(length: f64, front: f64, back: f64) -> (f64, f64) {
    let overlap = length - (front - back).abs();
    let margin = (15.0 * MM_TO_PT).min(overlap * 0.5 - RULER_CLEARANCE);
    (margin - front.min(back), length - margin - front.max(back))
}

const MM: f64 = MM_TO_PT;
// Fold rulers: half-lengths of the half-millimetre, millimetre and zero
// ticks, label and caption sizes, and the gaps between their parts.
const TICK_HALF: [f64; 3] = [0.6 * MM, 1.1 * MM, 1.6 * MM];

/// Whole millimetres a fold ruler reaches each way from the printed fold.
/// The ruler moves with the current correction `correction_mm`, and the
/// printer's own error may reach the correction bound the other way, so a
/// crease can fall up to the bound plus the correction from the ruler's 0.
fn ruler_reach_mm(correction_mm: f64) -> i32 {
    (PRINT_OFFSET_MAX_MM + correction_mm.abs()).ceil() as i32
}

fn ruler_half_span(reach: i32) -> f64 {
    f64::from(reach) * MM
}

// Every millimetre is numbered small; multiples of 5 are bold at full size.
// Helvetica-Bold's digits, `+` and `-` share Helvetica's widths. A bold
// "+10" leaves room for the "+8" 2 mm beside it in the same row.
const LABEL_SIZE: f64 = 4.0;
const MINOR_LABEL_SIZE: f64 = 3.6;
const CAPTION_SIZE: f64 = 5.0;
/// Some printers drop or refuse text set smaller.
const MIN_TEXT_SIZE: f64 = 3.0;
const RULER_GAP: f64 = 0.4 * MM;
const CLEARANCE: f64 = MM;
const WEDGE_INSET: f64 = 3.0 * MM;
const WEDGE_SIZE: f64 = 8.0 * MM;
// The front wedge's label: its size, and its baseline below the wedge's top.
const WEDGE_LABEL_SIZE: f64 = 7.0;
const WEDGE_LABEL_DROP: f64 = 6.0;
/// The shortest arm a lower corner target keeps beside the hints, and the
/// smallest size the hints set to make room for it. A row beside the image
/// shift Y ruler can still set smaller to clear it, though on any supported
/// stock and offset never below `MIN_TEXT_SIZE`.
const MIN_CORNER_ARM: f64 = 5.0 * MM;
const MIN_HINT_SIZE: f64 = 4.0;

fn ruler_label(mm: i32) -> String {
    if mm > 0 {
        format!("+{mm}")
    } else {
        mm.to_string()
    }
}

fn label_font(mm: i32) -> (&'static str, f64) {
    if mm % 5 == 0 {
        ("F2", LABEL_SIZE)
    } else {
        ("F1", MINOR_LABEL_SIZE)
    }
}

fn label_width(mm: i32) -> f64 {
    text_width(&ruler_label(mm), label_font(mm).1)
}

fn widest_label(reach: i32) -> f64 {
    (-reach..=reach).map(label_width).fold(0.0, f64::max)
}

/// The horizontal image shift X ruler crossing the vertical fold, in the front's frame.
/// Its caption sits on whichever side of the ruler has room for it.
struct XRuler {
    reach: i32,
    fold_x: f64,
    base_y: f64,
    caption: Vec<&'static str>,
    /// The left end of the caption lines.
    caption_x: f64,
    caption_size: f64,
}

impl XRuler {
    // Labels of even millimetres sit above the ticks, so the fold line,
    // which stops below the ruler, never crosses the 0.
    fn top(&self) -> f64 {
        self.base_y + TICK_HALF[2] + RULER_GAP + LABEL_SIZE * CAP_HEIGHT
    }

    fn bottom(&self) -> f64 {
        self.base_y - TICK_HALF[1] - RULER_GAP - LABEL_SIZE * CAP_HEIGHT
    }

    /// The left and right ends of the ruler, its labels and its caption.
    fn span(&self) -> (f64, f64) {
        let ticks = ruler_half_span(self.reach) + widest_label(self.reach);
        let caption_w = widest_line(&self.caption) * self.caption_size;
        (
            (self.fold_x - ticks).min(self.caption_x),
            (self.fold_x + ticks).max(self.caption_x + caption_w),
        )
    }
}

/// The vertical image shift Y ruler crossing the half-height line near the
/// front's left edge, with its caption turned to read bottom to top.
struct YRuler {
    reach: i32,
    half_y: f64,
    caption_x: f64,
    caption_mid: f64,
    caption_len: f64,
    caption_size: f64,
    tick_x: f64,
}

impl YRuler {
    /// `room` is the frame's usable height below the corner wedge. The
    /// caption stays centred on the ruler unless that would leave the room.
    fn new(
        reach: i32,
        left: f64,
        half_y: f64,
        room: (f64, f64),
        caption: [&str; 2],
        wedge: bool,
    ) -> Self {
        let unit_len = caption
            .iter()
            .map(|line| text_width(line, 1.0))
            .fold(0.0, f64::max);
        let caption_size = CAPTION_SIZE.min((room.1 - room.0) / unit_len).max(0.0);
        let caption_len = unit_len * caption_size;
        let caption_mid = half_y
            .min(room.1 - caption_len * 0.5)
            .max(room.0 + caption_len * 0.5);
        let caption_x = left + CLEARANCE + caption_size * CAP_HEIGHT;
        let mut labels_left = caption_x + caption_size * 1.25 + caption_size * 0.25 + RULER_GAP;
        if wedge {
            labels_left = labels_left.max(left + WEDGE_INSET + WEDGE_SIZE + CLEARANCE);
        }
        Self {
            reach,
            half_y,
            caption_x,
            caption_mid,
            caption_len,
            caption_size,
            tick_x: labels_left + widest_label(reach) + RULER_GAP + TICK_HALF[2],
        }
    }

    fn right(&self) -> f64 {
        self.tick_x + TICK_HALF[1] + RULER_GAP + widest_label(self.reach) + 2.0 * MM
    }

    fn half_height(reach: i32) -> f64 {
        ruler_half_span(reach) + LABEL_SIZE * CAP_HEIGHT * 0.5
    }

    /// The heights the ruler and its caption cover.
    fn span(&self) -> (f64, f64) {
        let half = Self::half_height(self.reach);
        (
            (self.caption_mid - self.caption_len * 0.5).min(self.half_y - half),
            (self.caption_mid + self.caption_len * 0.5).max(self.half_y + half),
        )
    }
}

/// Advance width of bold Helvetica (`F2`). Digits, `+` and `-` match regular
/// Helvetica; mixed uppercase/punctuation labels run ~4% wider, with an extra
/// margin reserved when checking bounds.
fn bold_text_width(text: &str, size: f64) -> f64 {
    let factor = if text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-'))
    {
        1.0
    } else {
        1.04
    };
    text_width(text, size) * factor
}

/// Geometry of the Back face's open center bullseye and non-colliding single-sided
/// `BACK X` (below center) and `BACK Y` (right of center) millimeter scales.
#[derive(Clone, Copy, Debug)]
struct BackCenterScale {
    /// Whole even millimetres each scale reaches in both directions (10, 8, 6, or 4).
    reach_mm: i32,
    /// Outer radius of the open center bullseye ring (mm).
    bullseye_r_mm: f64,
    /// Distance below `cy` to the BACK X spine (mm).
    bar_x_off_mm: f64,
    /// Distance right of `cx` to the BACK Y spine (mm).
    bar_y_off_mm: f64,
    /// Length of the 0, even-mm, odd-mm, and 0.5 mm ticks (mm).
    tick_zero_mm: f64,
    tick_even_mm: f64,
    tick_odd_mm: f64,
    tick_half_mm: f64,
    /// Font sizes (pt) for even-mm numbers, bold `0`, and axis titles.
    num_size: f64,
    zero_size: f64,
    axis_size: f64,
    x_title: &'static str,
    y_title: &'static str,
}

impl BackCenterScale {
    const TIERS: [Self; 4] = [
        Self {
            reach_mm: 10,
            bullseye_r_mm: 2.0,
            bar_x_off_mm: 6.0,
            bar_y_off_mm: 13.5,
            tick_zero_mm: 3.2,
            tick_even_mm: 2.5,
            tick_odd_mm: 1.7,
            tick_half_mm: 0.95,
            num_size: 4.1,
            zero_size: 4.6,
            axis_size: 5.0,
            x_title: "<- -X   BACK X (mm)   +X ->",
            y_title: "<- -Y   BACK Y (mm)   +Y ->",
        },
        Self {
            reach_mm: 8,
            bullseye_r_mm: 1.8,
            bar_x_off_mm: 5.5,
            bar_y_off_mm: 10.8,
            tick_zero_mm: 3.0,
            tick_even_mm: 2.3,
            tick_odd_mm: 1.6,
            tick_half_mm: 0.9,
            num_size: 4.2,
            zero_size: 4.6,
            axis_size: 4.4,
            x_title: "-X  BACK X (mm)  +X",
            y_title: "-Y  BACK Y (mm)  +Y",
        },
        Self {
            reach_mm: 6,
            bullseye_r_mm: 1.6,
            bar_x_off_mm: 4.5,
            bar_y_off_mm: 8.6,
            tick_zero_mm: 2.6,
            tick_even_mm: 2.1,
            tick_odd_mm: 1.4,
            tick_half_mm: 0.85,
            num_size: 4.0,
            zero_size: 4.4,
            axis_size: 4.0,
            x_title: "-X BACK X +X",
            y_title: "-Y BACK Y +Y",
        },
        Self {
            reach_mm: 4,
            bullseye_r_mm: 1.4,
            bar_x_off_mm: 3.5,
            bar_y_off_mm: 6.2,
            tick_zero_mm: 2.2,
            tick_even_mm: 1.8,
            tick_odd_mm: 1.25,
            tick_half_mm: 0.75,
            num_size: 3.8,
            zero_size: 4.0,
            axis_size: 3.6,
            x_title: "BACK X",
            y_title: "BACK Y",
        },
    ];

    /// Distance below `cy` to the bottom of the BACK X axis title (mm).
    fn x_band_bottom_mm(self) -> f64 {
        let num_top = self.bar_x_off_mm + self.tick_zero_mm + 0.55;
        let num_desc = num_top + (CAP_HEIGHT + 0.21) * self.zero_size / MM;
        let title_top = num_desc + 0.7;
        title_top + (CAP_HEIGHT + 0.21) * self.axis_size / MM
    }

    /// Distance right of `cx` to the right edge of the BACK Y axis title (mm).
    fn y_band_right_mm(self) -> f64 {
        let num_left = self.bar_y_off_mm + self.tick_zero_mm + 0.6;
        let widest_num = bold_text_width(&ruler_label(self.reach_mm), self.num_size) / MM;
        let title_left = num_left + widest_num + 0.9;
        title_left + (CAP_HEIGHT + 0.21) * self.axis_size / MM
    }

    /// Distance left of `cx` covered by BACK X ticks, `-reach`, or axis title (mm).
    fn x_band_left_mm(self) -> f64 {
        let end_num = f64::from(self.reach_mm)
            + bold_text_width(&ruler_label(-self.reach_mm), self.num_size) * 0.5 / MM;
        let title_half = bold_text_width(self.x_title, self.axis_size) * 0.5 / MM;
        end_num.max(title_half).max(self.bullseye_r_mm)
    }

    /// Distance above `cy` covered by BACK Y ticks, `+reach`, or rotated axis title (mm).
    fn y_band_top_mm(self) -> f64 {
        let end_num = f64::from(self.reach_mm) + 0.6 * self.num_size / MM;
        let title_half = bold_text_width(self.y_title, self.axis_size) * 0.5 / MM;
        end_num.max(title_half).max(self.bullseye_r_mm)
    }

    /// Distance below `cy` covered by either BACK X or BACK Y (mm).
    fn total_down_mm(self) -> f64 {
        self.x_band_bottom_mm().max(self.y_band_top_mm())
    }

    /// First point below `cy` where the Back vertical guide can resume past BACK X (mm).
    fn vertical_resume_mm(self) -> f64 {
        self.x_band_bottom_mm() + 1.0
    }

    /// First point right of `cx` where the Back horizontal guide can resume past BACK Y (mm).
    fn horizontal_resume_mm(self) -> f64 {
        self.y_band_right_mm() + 1.0
    }

    /// Bounding box of the Back center cluster in Back coordinates `[left, bottom, right, top]`.
    fn bounds(self, cx: f64, cy: f64) -> [f64; 4] {
        [
            cx - self.x_band_left_mm() * MM,
            cy - self.total_down_mm() * MM,
            cx + self.y_band_right_mm() * MM,
            cy + self.y_band_top_mm() * MM,
        ]
    }

    /// Pick the largest readable tier that fits inside the available sheet room and
    /// leaves the Back guides clear of the labels (falling back to the most compact tier).
    fn choose(
        avail_left_mm: f64,
        avail_right_mm: f64,
        avail_down_mm: f64,
        avail_up_mm: f64,
        max_arm_right_mm: f64,
        max_arm_down_mm: f64,
    ) -> Self {
        let fits_box = |s: Self| {
            s.x_band_left_mm() <= avail_left_mm
                && s.y_band_right_mm() <= avail_right_mm
                && s.total_down_mm() <= avail_down_mm
                && s.y_band_top_mm() <= avail_up_mm
        };
        // Prefer a tier where both Front crosshair arms extend completely past the
        // BACK X and BACK Y label bands (giving generous drift crossing AND clean stubs).
        if let Some(tier) = Self::TIERS.into_iter().find(|&s| {
            fits_box(s)
                && max_arm_right_mm >= s.horizontal_resume_mm() + 0.5
                && max_arm_down_mm >= s.vertical_resume_mm() + 0.5
        }) {
            return tier;
        }
        Self::TIERS
            .into_iter()
            .find(|&s| fits_box(s))
            .unwrap_or(*Self::TIERS.last().expect("tiers"))
    }
}

/// Asymmetric crosshair arm lengths in Back coordinates: `[left, right, down, up]` in mm.
/// On standard stock all four equal `MAX_CENTER_ARM_MM` (30 mm). On cramped stock, each
/// arm stops politely before whatever ruler, title, or hint borders that side, and never
/// terminates inside a Back scale label band.
#[derive(Clone, Copy, Debug)]
struct CrosshairArms {
    left_mm: f64,
    right_mm: f64,
    down_mm: f64,
    up_mm: f64,
}

impl CrosshairArms {
    /// Mirror horizontally into Front coordinates so every Front vertex registers with Back.
    fn mirrored(self) -> Self {
        Self {
            left_mm: self.right_mm,
            right_mm: self.left_mm,
            down_mm: self.down_mm,
            up_mm: self.up_mm,
        }
    }

    fn segments(self, x: f64, y: f64) -> [[f64; 4]; 2] {
        [
            [x - self.left_mm * MM, y, x + self.right_mm * MM, y],
            [x, y - self.down_mm * MM, x, y + self.up_mm * MM],
        ]
    }
}

/// Maximum half-length of the center crosshair arms when stock has room (mm).
/// At 30 mm, even a full ±10 mm printer shift still slices cleanly past both
/// BACK X (6..9.2 mm) and BACK Y (13.5..16.7 mm) tick bars.
const MAX_CENTER_ARM_MM: f64 = 30.0;
const MAX_CORNER_OUT_ARM_MM: f64 = 10.0;
const MAX_CORNER_IN_ARM_MM: f64 = 14.0;

/// Keep an arm's tip out of a scale's label band `[tick_tip, resume]` so Back's
/// guide line never crosses a number or axis title while keeping exact registration.
fn avoid_label_band(arm_mm: f64, tick_tip_mm: f64, resume_mm: f64) -> f64 {
    if arm_mm > tick_tip_mm && arm_mm < resume_mm + 0.5 {
        tick_tip_mm
    } else {
        arm_mm
    }
}

/// Draw a smooth vector circle using 4 cubic Bezier segments.
fn draw_circle(ops: &mut String, cx: f64, cy: f64, r: f64, lw: f64) {
    let k = 0.552_284_75 * r;
    let _ = writeln!(
        ops,
        "{lw:.2} w {:.3} {:.3} m {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c S",
        cx + r,
        cy,
        cx + r,
        cy + k,
        cx + k,
        cy + r,
        cx,
        cy + r,
        cx - k,
        cy + r,
        cx - r,
        cy + k,
        cx - r,
        cy,
        cx - r,
        cy - k,
        cx - k,
        cy - r,
        cx,
        cy - r,
        cx + k,
        cy - r,
        cx + r,
        cy - k,
        cx + r,
        cy,
    );
}

fn draw_back_center_scales(
    ops: &mut String,
    cx: f64,
    cy: f64,
    arms: CrosshairArms,
    scale: BackCenterScale,
) {
    let bull_r = scale.bullseye_r_mm * MM;
    let inner_r = (scale.bullseye_r_mm * 0.35).max(0.55) * MM;
    let bar_x_y = cy - scale.bar_x_off_mm * MM;
    let bar_y_x = cx + scale.bar_y_off_mm * MM;

    // Open center bullseye (two crisp concentric rings, zero waffle ticks).
    draw_circle(ops, cx, cy, bull_r, 0.55);
    draw_circle(ops, cx, cy, inner_r, 0.35);

    // Subtle dashed Back guide arms matching Front's exact outer endpoints,
    // interrupted cleanly across the bullseye and across the BACK X / BACK Y label bands.
    let _ = write!(ops, "0.35 w [2 2] 0 d ");
    // Left arm (-X)
    let _ = write!(
        ops,
        "{:.3} {cy:.3} m {:.3} {cy:.3} l ",
        cx - arms.left_mm * MM,
        cx - bull_r
    );
    // Top arm (+Y)
    let _ = write!(
        ops,
        "{cx:.3} {:.3} m {cx:.3} {:.3} l ",
        cy + bull_r,
        cy + arms.up_mm * MM
    );
    // Right arm (+X): when the arm stops on or before the 0-tick tip, draw straight to its
    // endpoint (lying along the 0 tick, clear of labels); otherwise stop at the BACK Y spine
    // and resume cleanly past the BACK Y labels.
    let right_tip = cx + arms.right_mm * MM;
    let right_tick_tip = bar_y_x + scale.tick_zero_mm * MM;
    let right_resume = cx + scale.horizontal_resume_mm() * MM;
    if right_tip <= right_tick_tip + 0.01 {
        let _ = write!(
            ops,
            "{:.3} {cy:.3} m {right_tip:.3} {cy:.3} l ",
            cx + bull_r
        );
    } else {
        let _ = write!(ops, "{:.3} {cy:.3} m {bar_y_x:.3} {cy:.3} l ", cx + bull_r);
        if right_tip > right_resume + 0.1 {
            let _ = write!(ops, "{right_resume:.3} {cy:.3} m {right_tip:.3} {cy:.3} l ");
        }
    }
    // Bottom arm (-Y): same clean interruption across BACK X labels.
    let down_tip = cy - arms.down_mm * MM;
    let down_tick_tip = bar_x_y - scale.tick_zero_mm * MM;
    let down_resume = cy - scale.vertical_resume_mm() * MM;
    if down_tip >= down_tick_tip - 0.01 {
        let _ = write!(ops, "{cx:.3} {:.3} m {cx:.3} {down_tip:.3} l ", cy - bull_r);
    } else {
        let _ = write!(ops, "{cx:.3} {:.3} m {cx:.3} {bar_x_y:.3} l ", cy - bull_r);
        if down_tip < down_resume - 0.1 {
            let _ = write!(ops, "{cx:.3} {down_resume:.3} m {cx:.3} {down_tip:.3} l ");
        }
    }
    ops.push_str("S [] 0 d\n");

    // --- BACK X single-sided ruler (below center, ticks hanging downward) ---
    let reach = scale.reach_mm;
    let span = f64::from(reach) * MM;
    let _ = writeln!(
        ops,
        "0.55 w {:.3} {bar_x_y:.3} m {:.3} {bar_x_y:.3} l S",
        cx - span - 0.6 * MM,
        cx + span + 0.6 * MM
    );
    let num_base_y = bar_x_y - (scale.tick_zero_mm + 0.55) * MM - scale.zero_size * CAP_HEIGHT;
    for half in -2 * reach..=2 * reach {
        let x = cx + f64::from(half) * 0.5 * MM;
        let is_zero = half == 0;
        let is_even = half % 4 == 0;
        let is_int = half % 2 == 0;
        let (len, lw) = if is_zero {
            (scale.tick_zero_mm, 0.72)
        } else if is_even {
            (scale.tick_even_mm, 0.52)
        } else if is_int {
            (scale.tick_odd_mm, 0.40)
        } else {
            (scale.tick_half_mm, 0.25)
        };
        let _ = writeln!(
            ops,
            "{lw:.2} w {x:.3} {bar_x_y:.3} m {x:.3} {:.3} l S",
            bar_x_y - len * MM
        );
        if is_even {
            let mm = half / 2;
            let label = ruler_label(mm);
            let fs = if is_zero {
                scale.zero_size
            } else {
                scale.num_size
            };
            let w = bold_text_width(&label, fs);
            // Offset `+10` slightly right (and `-10` slightly left) so even at 4.4 pt
            // bold it keeps clear white space beside `+8` / `-8` in Poppler `-bbox`.
            let lx = if mm == 10 {
                let prev_right = cx + 8.0 * MM + bold_text_width("+8", fs) * 0.5;
                (x - w * 0.5).max(prev_right + 0.55)
            } else if mm == -10 {
                let prev_left = cx - 8.0 * MM - bold_text_width("-8", fs) * 0.5;
                (x - w * 0.5).min(prev_left - 0.55 - w)
            } else {
                x - w * 0.5
            };
            let _ = writeln!(
                ops,
                "BT /F2 {fs:.2} Tf {lx:.3} {num_base_y:.3} Td ({label}) Tj ET"
            );
        }
    }
    let x_title_w = bold_text_width(scale.x_title, scale.axis_size);
    let x_title_y = num_base_y - 0.21 * scale.zero_size - 0.7 * MM - scale.axis_size * CAP_HEIGHT;
    let _ = writeln!(
        ops,
        "BT /F2 {:.2} Tf {:.3} {x_title_y:.3} Td ({}) Tj ET",
        scale.axis_size,
        cx - x_title_w * 0.5,
        scale.x_title
    );

    // --- BACK Y single-sided ruler (right of center, ticks extending rightward) ---
    let _ = writeln!(
        ops,
        "0.55 w {bar_y_x:.3} {:.3} m {bar_y_x:.3} {:.3} l S",
        cy - span - 0.6 * MM,
        cy + span + 0.6 * MM
    );
    let num_x = bar_y_x + (scale.tick_zero_mm + 0.6) * MM;
    for half in -2 * reach..=2 * reach {
        let y = cy + f64::from(half) * 0.5 * MM;
        let is_zero = half == 0;
        let is_even = half % 4 == 0;
        let is_int = half % 2 == 0;
        let (len, lw) = if is_zero {
            (scale.tick_zero_mm, 0.72)
        } else if is_even {
            (scale.tick_even_mm, 0.52)
        } else if is_int {
            (scale.tick_odd_mm, 0.40)
        } else {
            (scale.tick_half_mm, 0.25)
        };
        let _ = writeln!(
            ops,
            "{lw:.2} w {bar_y_x:.3} {y:.3} m {:.3} {y:.3} l S",
            bar_y_x + len * MM
        );
        if is_even {
            let mm = half / 2;
            let label = ruler_label(mm);
            let fs = if is_zero {
                scale.zero_size
            } else {
                scale.num_size
            };
            let ly = y - fs * CAP_HEIGHT * 0.5;
            let _ = writeln!(
                ops,
                "BT /F2 {fs:.2} Tf {num_x:.3} {ly:.3} Td ({label}) Tj ET"
            );
        }
    }
    let widest_num = bold_text_width(&ruler_label(reach), scale.num_size);
    let y_title_x = num_x + widest_num + 0.9 * MM + scale.axis_size * CAP_HEIGHT;
    let y_title_len = bold_text_width(scale.y_title, scale.axis_size);
    let _ = writeln!(
        ops,
        "BT /F2 {:.2} Tf 0 1 -1 0 {y_title_x:.3} {:.3} Tm ({}) Tj ET",
        scale.axis_size,
        cy - y_title_len * 0.5,
        scale.y_title
    );
}

/// Geometry of a corner Back target's non-colliding single-sided 1 mm X and Y tick bars.
#[derive(Clone, Copy, Debug)]
struct CornerTicks {
    reach_mm: i32,
    bar_x_off_mm: f64,
    bar_y_off_mm: f64,
    tick_zero_mm: f64,
    tick_five_mm: f64,
    tick_one_mm: f64,
}

impl CornerTicks {
    fn for_inward_arm(inward_mm: f64) -> Self {
        if inward_mm >= 9.0 {
            Self {
                reach_mm: 5,
                bar_x_off_mm: 3.0,
                bar_y_off_mm: 6.0,
                tick_zero_mm: 2.0,
                tick_five_mm: 1.8,
                tick_one_mm: 1.2,
            }
        } else {
            Self {
                reach_mm: 3,
                bar_x_off_mm: 2.4,
                bar_y_off_mm: 4.2,
                tick_zero_mm: 1.6,
                tick_five_mm: 1.4,
                tick_one_mm: 1.0,
            }
        }
    }
}

fn corner_arms(ix: f64, iy: f64, out_mm: f64, in_mm: f64) -> CrosshairArms {
    CrosshairArms {
        left_mm: if ix < 0.0 { in_mm } else { out_mm },
        right_mm: if ix > 0.0 { in_mm } else { out_mm },
        down_mm: if iy < 0.0 { in_mm } else { out_mm },
        up_mm: if iy > 0.0 { in_mm } else { out_mm },
    }
}

fn draw_back_corner_target(
    ops: &mut String,
    tx: f64,
    ty: f64,
    ix: f64,
    iy: f64,
    arms: CrosshairArms,
    ticks: CornerTicks,
) {
    let bull_r = 1.2 * MM;
    draw_circle(ops, tx, ty, bull_r, 0.45);
    // Dashed Back guide crosshair stopping cleanly at the open bullseye ring while
    // keeping Front's exact outer endpoints.
    let _ = writeln!(
        ops,
        "0.35 w [2 2] 0 d {:.3} {ty:.3} m {:.3} {ty:.3} l {:.3} {ty:.3} m {:.3} {ty:.3} l {tx:.3} {:.3} m {tx:.3} {:.3} l {tx:.3} {:.3} m {tx:.3} {:.3} l S [] 0 d",
        tx - arms.left_mm * MM,
        tx - bull_r,
        tx + bull_r,
        tx + arms.right_mm * MM,
        ty - arms.down_mm * MM,
        ty - bull_r,
        ty + bull_r,
        ty + arms.up_mm * MM
    );

    let span = f64::from(ticks.reach_mm) * MM;
    // Corner X tick bar (offset inward along Y, ticks point further inward along Y).
    let bx_y = ty + iy * ticks.bar_x_off_mm * MM;
    let _ = writeln!(
        ops,
        "0.45 w {:.3} {bx_y:.3} m {:.3} {bx_y:.3} l S",
        tx - span,
        tx + span
    );
    for mm in -ticks.reach_mm..=ticks.reach_mm {
        let x = tx + f64::from(mm) * MM;
        let (len, lw) = if mm == 0 {
            (ticks.tick_zero_mm, 0.60)
        } else if mm.abs() == ticks.reach_mm {
            (ticks.tick_five_mm, 0.48)
        } else {
            (ticks.tick_one_mm, 0.32)
        };
        let _ = writeln!(
            ops,
            "{lw:.2} w {x:.3} {bx_y:.3} m {x:.3} {:.3} l S",
            bx_y + iy * len * MM
        );
    }

    // Corner Y tick bar (offset inward along X past X bar's span, ticks point further inward).
    let by_x = tx + ix * ticks.bar_y_off_mm * MM;
    let _ = writeln!(
        ops,
        "0.45 w {by_x:.3} {:.3} m {by_x:.3} {:.3} l S",
        ty - span,
        ty + span
    );
    for mm in -ticks.reach_mm..=ticks.reach_mm {
        let y = ty + f64::from(mm) * MM;
        let (len, lw) = if mm == 0 {
            (ticks.tick_zero_mm, 0.60)
        } else if mm.abs() == ticks.reach_mm {
            (ticks.tick_five_mm, 0.48)
        } else {
            (ticks.tick_one_mm, 0.32)
        };
        let _ = writeln!(
            ops,
            "{lw:.2} w {by_x:.3} {y:.3} m {:.3} {y:.3} l S",
            by_x + ix * len * MM
        );
    }
}

fn draw_front_target(ops: &mut String, tx: f64, ty: f64, arms: CrosshairArms, is_center: bool) {
    let lw = if is_center { 0.75 } else { 0.60 };
    let dot_r = if is_center { 0.35 * MM } else { 0.28 * MM };
    let _ = writeln!(
        ops,
        "{lw:.2} w {:.3} {ty:.3} m {:.3} {ty:.3} l {tx:.3} {:.3} m {tx:.3} {:.3} l S",
        tx - arms.left_mm * MM,
        tx + arms.right_mm * MM,
        ty - arms.down_mm * MM,
        ty + arms.up_mm * MM
    );
    // Tiny solid center dot (re f) registers inside Back's open bullseye ring without
    // obscuring the flanking BACK X / BACK Y scales.
    let _ = writeln!(
        ops,
        "{:.3} {:.3} {:.3} {:.3} re f",
        tx - dot_r,
        ty - dot_r,
        dot_r * 2.0,
        dot_r * 2.0
    );
}

fn segments_cross(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] + CLEARANCE
        && b[0] <= a[2] + CLEARANCE
        && a[1] <= b[3] + CLEARANCE
        && b[1] <= a[3] + CLEARANCE
}

fn build_calibration_side_ops(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_w: f64,
    sheet_h: f64,
) -> String {
    let mut ops = side_ops(spec, is_back, sheet_w, sheet_h, !is_back);
    if !is_back {
        ops.push_str(&edge_gauge_ops(spec, sheet_w, sheet_h));
    }
    ops
}

/// The registration frame in the back's upright frame: left, right, bottom, top.
fn registration_frame(spec: &ImpositionSpec, sheet_w: f64, sheet_h: f64) -> [f64; 4] {
    let (front_x, front_y) = spec.side_offset_mm(false);
    let (back_x, back_y) = spec.side_offset_mm(true);
    // The book turn mirrors the front's X, so its drawing moves by -X here.
    let (left, right) = registration_span(sheet_w, -front_x * MM, back_x * MM);
    let (bottom, top) = registration_span(sheet_h, front_y * MM, back_y * MM);
    [left, right, bottom, top]
}

// Edge gauges: whole-millimetre ticks running in from each paper edge, their
// half-lengths for 1, 5 and 10 mm, and the size of their 5 and 10 labels.
const EDGE_GAUGE_MM: i32 = 10;
const EDGE_GAUGE_MIN_MM: i32 = 3;
const EDGE_TICK_HALF: [f64; 3] = [0.8 * MM, 1.4 * MM, 2.0 * MM];
const EDGE_LABEL_SIZE: f64 = 4.0;

/// One gauge: where it meets the paper edge, the inward direction, and how
/// many millimetres it runs before the registration frame.
struct EdgeGauge {
    origin: (f64, f64),
    inward: (f64, f64),
    reach: i32,
}

impl EdgeGauge {
    /// Labels sit beside the ticks, on the right of a gauge running up or
    /// down and above one running sideways.
    fn across(&self) -> (f64, f64) {
        (self.inward.1.abs(), self.inward.0.abs())
    }

    fn at(&self, mm: f64) -> (f64, f64) {
        (
            self.origin.0 + self.inward.0 * mm * MM,
            self.origin.1 + self.inward.1 * mm * MM,
        )
    }
}

/// A gauge at each paper edge of the front, a quarter of the way along it and
/// clear of the folds. The page itself carries them, so their 0 is the paper
/// edge whatever the print correction, and a printer clips the ticks inside its
/// unprintable border: the first tick that prints gives the border's width.
/// Each stops short of the front's registration frame, and a gauge with less
/// than 3 mm of room is left out.
fn edge_gauges(spec: &ImpositionSpec, sheet_w: f64, sheet_h: f64) -> Vec<EdgeGauge> {
    let [left, right, bottom, top] = registration_frame(spec, sheet_w, sheet_h);
    let (front_x, front_y) = spec.side_offset_mm(false);
    // The front's frame as printed, mirrored about the sheet middle and moved by the correction.
    let frame = [
        sheet_w - right + front_x * MM,
        sheet_w - left + front_x * MM,
        bottom + front_y * MM,
        top + front_y * MM,
    ];
    let label_half = [
        EDGE_LABEL_SIZE * CAP_HEIGHT * 0.5,
        text_width(&EDGE_GAUGE_MM.to_string(), EDGE_LABEL_SIZE) * 0.5,
    ];
    [
        ((sheet_w * 0.25, 0.0), (0.0, 1.0), frame[2]),
        ((sheet_w * 0.75, sheet_h), (0.0, -1.0), sheet_h - frame[3]),
        ((0.0, sheet_h * 0.75), (1.0, 0.0), frame[0]),
        ((sheet_w, sheet_h * 0.25), (-1.0, 0.0), sheet_w - frame[1]),
    ]
    .into_iter()
    .filter_map(|(origin, inward, room)| {
        let label = label_half[usize::from(inward.0 != 0.0)];
        let reach = (((room - CLEARANCE - label) / MM).floor() as i32).min(EDGE_GAUGE_MM);
        (reach >= EDGE_GAUGE_MIN_MM).then_some(EdgeGauge {
            origin,
            inward,
            reach,
        })
    })
    .collect()
}

fn edge_gauge_ops(spec: &ImpositionSpec, sheet_w: f64, sheet_h: f64) -> String {
    let mut ops = String::from("q 0 0 0 RG 0 0 0 rg 0.3 w\n");
    for gauge in edge_gauges(spec, sheet_w, sheet_h) {
        let (ax, ay) = gauge.across();
        let end = gauge.at(f64::from(gauge.reach));
        let _ = writeln!(
            ops,
            "{:.3} {:.3} m {:.3} {:.3} l S",
            gauge.origin.0, gauge.origin.1, end.0, end.1
        );
        for mm in 1..=gauge.reach {
            let half = EDGE_TICK_HALF[usize::from(mm % 5 == 0) + usize::from(mm % 10 == 0)];
            let (x, y) = gauge.at(f64::from(mm));
            let _ = writeln!(
                ops,
                "{:.3} {:.3} m {:.3} {:.3} l S",
                x - ax * half,
                y - ay * half,
                x + ax * half,
                y + ay * half
            );
            if mm % 5 == 0 {
                let label = mm.to_string();
                let gap = EDGE_TICK_HALF[2] + RULER_GAP;
                let (lx, ly) = if ax > 0.0 {
                    (x + gap, y - EDGE_LABEL_SIZE * CAP_HEIGHT * 0.5)
                } else {
                    (x - text_width(&label, EDGE_LABEL_SIZE) * 0.5, y + gap)
                };
                let _ = writeln!(
                    ops,
                    "BT /F1 {EDGE_LABEL_SIZE} Tf {lx:.3} {ly:.3} Td ({label}) Tj ET"
                );
            }
        }
    }
    ops.push_str("Q\n");
    ops
}

fn side_ops(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_w: f64,
    sheet_h: f64,
    rulers: bool,
) -> String {
    let mut ops = String::with_capacity(4096);
    let (front_x, front_y) = spec.side_offset_mm(false);
    let (back_x, back_y) = spec.side_offset_mm(true);
    let (front_x, front_y) = (front_x * MM, front_y * MM);
    let (back_x, back_y) = (back_x * MM, back_y * MM);
    let [left, right, bottom, top] = registration_frame(spec, sheet_w, sheet_h);
    let mid_x = sheet_w * 0.5;
    let half_y = sheet_h * 0.5;
    let cx = mid_x
        .max(left + RULER_CLEARANCE)
        .min(right - RULER_CLEARANCE);
    let cy = half_y
        .max(bottom + RULER_CLEARANCE)
        .min(top - RULER_CLEARANCE);

    // Lay out in the front's frame, which mirrors X about the sheet middle.
    // Move the matching front marks with the frame so the distance to their
    // back counterparts is still the full offset.
    let (front_left, front_right) = (sheet_w - right, sheet_w - left);
    let front_cx = sheet_w - cx;
    let inner_w = (right - left - 10.0 * MM).max(60.0 * MM);

    // Wrap between instructions, filling each row while it fits the frame.
    // The offsets the sheet was made with start a row of their own. On short
    // stock the hints set smaller, fitting more to a row, until they leave the
    // lower corner targets their shortest arm.
    let y1 = bottom + 22.0 * MM;
    let hint_room = y1 - CLEARANCE - MIN_CORNER_ARM - bottom - 3.0 * MM;
    let hint_rows = [false, true].map(|back| {
        let (hints, made_with) = side_hints(spec, back);
        let longest = hints
            .iter()
            .map(|s| s.len())
            .chain(made_with.as_ref().map(String::len))
            .max()
            .unwrap_or(1) as f64;
        let mut size = (inner_w / (longest * 0.53)).min(7.5);
        loop {
            let mut rows = fill_rows(hints.iter().copied(), size, inner_w);
            rows.extend(made_with.clone());
            let height = (rows.len() - 1) as f64 * size * 1.25 + CAP_HEIGHT * size;
            if height <= hint_room || size <= MIN_HINT_SIZE {
                break (size, rows);
            }
            size = (size - 0.25).max(MIN_HINT_SIZE);
        }
    });
    // The hint lines of either face print from the bottom up and end here.
    let hint_top = hint_rows
        .iter()
        .map(|(size, rows)| {
            bottom + 3.0 * MM + (rows.len() - 1) as f64 * size * 1.25 + CAP_HEIGHT * size
        })
        .fold(bottom, f64::max);
    let x_caption = fold_caption(true, sheet_w / MM, sheet_h / MM);
    let y_caption = fold_caption(false, sheet_w / MM, sheet_h / MM);

    let below_wedge = top - WEDGE_INSET - WEDGE_SIZE - CLEARANCE;
    let wedge_label_bottom = top - WEDGE_INSET - WEDGE_LABEL_DROP - 0.21 * WEDGE_LABEL_SIZE;
    // The instruction may also break at its middle word gap, to read
    // larger in a narrow frame.
    let x_caption_narrow: Vec<_> = x_caption[0]
        .match_indices(' ')
        .map(|(i, _)| i)
        .min_by_key(|&i| i.abs_diff(x_caption[0].len() / 2))
        .map_or(x_caption[0..1].to_vec(), |i| {
            vec![&x_caption[0][..i], &x_caption[0][i + 1..]]
        })
        .into_iter()
        .chain([x_caption[1]])
        .collect();
    let below_title = top - 16.0 * MM;
    let x_ruler_box = |r: &XRuler| {
        let (left, right) = r.span();
        [left, r.bottom(), right, r.top()]
    };

    let x1 = left + 18.0 * MM;
    let x2 = right - 18.0 * MM;
    let y2 = top - 26.0 * MM;
    // On short stock leave a gap between upper/lower corner arms, and stop the
    // lower arms above the hint lines. Outward arms stay <= 10 mm to clear frame,
    // title and hints; inward arms reach up to 14 mm so even a full ±5 mm corner
    // drift slices cleanly across both single-sided corner tick bars.
    let corner_out_mm = ((y2 - y1) * 0.5 / MM - 1.0)
        .min(MAX_CORNER_OUT_ARM_MM)
        .min((y1 - hint_top - CLEARANCE) / MM);
    let corner_in_mm = ((y2 - y1) * 0.5 / MM - 1.0)
        .min(MAX_CORNER_IN_ARM_MM)
        .max(corner_out_mm);
    let corner_ticks = CornerTicks::for_inward_arm(corner_in_mm);
    let front_corners = [x1, x2].map(|x| sheet_w - x);
    let front_corner_specs = [
        (front_corners[1], y1, 1.0, 1.0),
        (front_corners[0], y1, -1.0, 1.0),
        (front_corners[1], y2, 1.0, -1.0),
        (front_corners[0], y2, -1.0, -1.0),
    ];
    let back_corner_specs = [
        (x1, y1, 1.0, 1.0),
        (x2, y1, -1.0, 1.0),
        (x1, y2, 1.0, -1.0),
        (x2, y2, -1.0, -1.0),
    ];
    let corner_hits = |area: [f64; 4]| {
        front_corner_specs.iter().any(|&(x, y, ix, iy)| {
            corner_arms(ix, iy, corner_out_mm, corner_in_mm)
                .segments(x, y)
                .iter()
                .any(|&arm| segments_cross(arm, area))
        })
    };
    let back_corner_box = |tx: f64, ty: f64, ix: f64, iy: f64| {
        let arms = corner_arms(ix, iy, corner_out_mm, corner_in_mm);
        let tick_reach = f64::from(corner_ticks.reach_mm) * MM;
        let bar_y_outer = (corner_ticks.bar_y_off_mm + corner_ticks.tick_zero_mm) * MM;
        let bar_x_outer = (corner_ticks.bar_x_off_mm + corner_ticks.tick_zero_mm) * MM;
        let min_x = (tx - arms.left_mm * MM)
            .min(tx - tick_reach)
            .min(tx + ix * bar_y_outer);
        let max_x = (tx + arms.right_mm * MM)
            .max(tx + tick_reach)
            .max(tx + ix * bar_y_outer);
        let min_y = (ty - arms.down_mm * MM)
            .min(ty - tick_reach)
            .min(ty + iy * bar_x_outer);
        let max_y = (ty + arms.up_mm * MM)
            .max(ty + tick_reach)
            .max(ty + iy * bar_x_outer);
        [min_x, min_y, max_x, max_y]
    };
    let min_centre_arm = 11.0 * MM;
    let back_title = side_title(spec, true);
    let back_title_fs = (inner_w / (back_title.len() as f64 * 0.61)).min(9.5);
    let back_title_bottom = top - 14.0 * MM - 0.21 * back_title_fs;

    // The image shift Y ruler runs along the left edge inside the frame. Title
    // and hint lines beside it make way, and it moves past the corner
    // wedge when the half-height line comes near the top.
    let layout = |x_reach: i32, y_reach: i32| {
        let y_ruler = YRuler::new(
            y_reach,
            front_left,
            half_y,
            (bottom + CLEARANCE, below_wedge),
            y_caption,
            half_y + YRuler::half_height(y_reach) > below_wedge,
        );
        let (y_low, y_high) = y_ruler.span();
        let y_box = [front_left, y_low, y_ruler.right(), y_high];
        // The caption goes right of the ruler in two lines. When that is
        // too small to read, it goes left, where the image shift Y ruler may
        // narrow the room, or breaks into three lines. It takes the first
        // place that reads, or the largest.
        let x_ruler_at = |base_y: f64| {
            let gap = ruler_half_span(x_reach) + widest_label(x_reach) * 0.5 + 1.5 * MM;
            let half_band = TICK_HALF[2] + RULER_GAP + LABEL_SIZE * CAP_HEIGHT;
            let left_end = if base_y - half_band < y_high + CLEARANCE
                && base_y + half_band > y_low - CLEARANCE
            {
                y_box[2] + CLEARANCE
            } else {
                front_left + 3.0 * MM
            };
            let right_room = front_right - 3.0 * MM - (mid_x + gap);
            let left_room = mid_x - gap - left_end;
            let placements = [
                (x_caption.to_vec(), true),
                (x_caption.to_vec(), false),
                (x_caption_narrow.clone(), true),
                (x_caption_narrow.clone(), false),
            ]
            .map(|(caption, right)| {
                let width = widest_line(&caption);
                let room = if right { right_room } else { left_room };
                let size = CAPTION_SIZE.min(room / width).max(0.0);
                let caption_x = if right {
                    mid_x + gap
                } else {
                    mid_x - gap - size * width
                };
                (caption, caption_x, size)
            });
            let largest = placements
                .iter()
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .cloned()
                .expect("four placements");
            let (caption, caption_x, caption_size) = placements
                .into_iter()
                .find(|p| p.2 >= MIN_TEXT_SIZE)
                .unwrap_or(largest);
            XRuler {
                reach: x_reach,
                fold_x: mid_x,
                base_y,
                caption,
                caption_x,
                caption_size,
            }
        };
        let mut x_ruler =
            x_ruler_at(below_title - TICK_HALF[2] - RULER_GAP - LABEL_SIZE * CAP_HEIGHT);
        let mut corners_fit = corner_out_mm >= MIN_CORNER_ARM / MM;
        if corners_fit && corner_hits(x_ruler_box(&x_ruler)) {
            let lowered = x_ruler_at(
                y2 - corner_in_mm * MM
                    - CLEARANCE
                    - TICK_HALF[2]
                    - RULER_GAP
                    - LABEL_SIZE * CAP_HEIGHT,
            );
            if lowered.bottom() - CLEARANCE - cy >= min_centre_arm {
                x_ruler = lowered;
            } else {
                corners_fit = false;
            }
        }
        corners_fit &= !corner_hits(y_box);

        // Compute directional center arm budgets in Back coordinates (Front mirrors left/right).
        let max_arm_left = MAX_CENTER_ARM_MM.min((cx - left) / MM - 1.5);
        let mut max_arm_right = MAX_CENTER_ARM_MM.min((right - cx) / MM - 1.5);
        // Front's leftward arm mirrors to Back's rightward arm; keep it clear of Front's Y ruler.
        if cy > y_low - CLEARANCE && cy < y_high + CLEARANCE {
            max_arm_right = max_arm_right.min((front_cx - y_box[2] - CLEARANCE) / MM);
        }
        let max_arm_down = MAX_CENTER_ARM_MM.min((cy - hint_top - CLEARANCE) / MM);
        let max_arm_up = MAX_CENTER_ARM_MM
            .min((back_title_bottom - cy - CLEARANCE) / MM)
            .min((x_ruler.bottom() - CLEARANCE - cy) / MM);

        // Choose the largest non-colliding BackCenterScale that fits cleanly inside the frame,
        // above hints, below title & fold-line top, and ideally inside the horizontal/vertical arms.
        let fold_top_room_mm = (x_ruler.bottom() - RULER_GAP - cy) / MM - 1.5;
        let avail_left_mm = (cx - left) / MM - 2.0;
        let avail_right_mm = (right - cx) / MM - 2.0;
        let avail_down_mm = (cy - hint_top) / MM - 2.5;
        let avail_up_mm = ((back_title_bottom - cy) / MM - 1.5).min(fold_top_room_mm);
        let back_scale = BackCenterScale::choose(
            avail_left_mm,
            avail_right_mm,
            avail_down_mm,
            avail_up_mm,
            max_arm_right,
            max_arm_down,
        );

        let mut center_arms = CrosshairArms {
            left_mm: max_arm_left,
            right_mm: avoid_label_band(
                max_arm_right,
                back_scale.bar_y_off_mm + back_scale.tick_zero_mm,
                back_scale.horizontal_resume_mm(),
            ),
            down_mm: avoid_label_band(
                max_arm_down,
                back_scale.bar_x_off_mm + back_scale.tick_zero_mm,
                back_scale.vertical_resume_mm(),
            ),
            up_mm: max_arm_up,
        };

        // Ensure corners stay strictly clear of both the center Back scale box and center arms.
        let scale_box = back_scale.bounds(cx, cy);
        if corners_fit {
            let corner_overlaps_scale = back_corner_specs.iter().any(|&(tx, ty, ix, iy)| {
                segments_cross(back_corner_box(tx, ty, ix, iy), scale_box)
            });
            if corner_overlaps_scale {
                corners_fit = false;
            } else {
                // If a center arm would reach a corner target (e.g. A5 Landscape), shorten only
                // that arm slightly if it stays outside the Back scale label band; otherwise hide corners.
                let mut check_arms = center_arms;
                for &(tx, ty, ix, iy) in &back_corner_specs {
                    let cbox = back_corner_box(tx, ty, ix, iy);
                    if cy >= cbox[1] - CLEARANCE && cy <= cbox[3] + CLEARANCE {
                        if tx < cx {
                            check_arms.left_mm =
                                check_arms.left_mm.min((cx - cbox[2] - CLEARANCE) / MM);
                        } else {
                            check_arms.right_mm =
                                check_arms.right_mm.min((cbox[0] - cx - CLEARANCE) / MM);
                        }
                    }
                    if cx >= cbox[0] - CLEARANCE && cx <= cbox[2] + CLEARANCE {
                        if ty < cy {
                            check_arms.down_mm =
                                check_arms.down_mm.min((cy - cbox[3] - CLEARANCE) / MM);
                        } else {
                            check_arms.up_mm =
                                check_arms.up_mm.min((cbox[1] - cy - CLEARANCE) / MM);
                        }
                    }
                }
                check_arms.right_mm = avoid_label_band(
                    check_arms.right_mm,
                    back_scale.bar_y_off_mm + back_scale.tick_zero_mm,
                    back_scale.horizontal_resume_mm(),
                );
                check_arms.down_mm = avoid_label_band(
                    check_arms.down_mm,
                    back_scale.bar_x_off_mm + back_scale.tick_zero_mm,
                    back_scale.vertical_resume_mm(),
                );
                let arms_still_cross_scale = check_arms.right_mm
                    >= back_scale.bar_y_off_mm + back_scale.tick_zero_mm - 0.01
                    && check_arms.down_mm
                        >= back_scale.bar_x_off_mm + back_scale.tick_zero_mm - 0.01
                    && check_arms.left_mm >= back_scale.bullseye_r_mm + 2.0
                    && check_arms.up_mm >= back_scale.bullseye_r_mm + 2.0;
                if arms_still_cross_scale {
                    center_arms = check_arms;
                } else {
                    corners_fit = false;
                }
            }
        }

        let min_arm = center_arms
            .left_mm
            .min(center_arms.right_mm)
            .min(center_arms.down_mm)
            .min(center_arms.up_mm);
        let crowded = segments_cross(x_ruler_box(&x_ruler), y_box)
            || y_box[2] + CLEARANCE > mid_x
            || y_high + CLEARANCE > wedge_label_bottom
            || x_ruler.caption_size.min(y_ruler.caption_size) < MIN_TEXT_SIZE;
        (
            x_ruler,
            y_ruler,
            y_box,
            corners_fit,
            back_scale,
            center_arms,
            min_arm,
            crowded,
        )
    };
    // Each ruler spans the bound plus its correction. On small stock both
    // shorten together, but never below the bound, until they keep clear of
    // each other and of the wedge label and every target keeps the room it
    // has beside rulers at the bound.
    let bound = PRINT_OFFSET_MAX_MM as i32;
    let wanted = [spec.print_offset_x_mm, spec.print_offset_y_mm].map(ruler_reach_mm);
    let base = layout(bound, bound);
    let (x_ruler, y_ruler, y_ruler_box, corners_fit, back_scale, center_arms, _, _) =
        (0..wanted[0].max(wanted[1]) - bound)
            .map(|k| layout((wanted[0] - k).max(bound), (wanted[1] - k).max(bound)))
            .find(|l| !l.7 && l.3 == base.3 && l.4.reach_mm >= base.4.reach_mm && l.6 >= base.6)
            .unwrap_or(base);
    let (y_low, y_high) = (y_ruler_box[1], y_ruler_box[3]);

    // Draw in this face's frame.
    let (left, right, face_cx, x1, x2) = if is_back {
        (left, right, cx, x1, x2)
    } else {
        (
            front_left,
            front_right,
            front_cx,
            front_corners[1],
            front_corners[0],
        )
    };

    ops.push_str("q 0 0 0 RG 0 0 0 rg\n");
    let (off_x, off_y) = if is_back {
        (back_x, back_y)
    } else {
        (front_x, front_y)
    };
    if spec.side_needs_180_rotation(is_back) {
        let _ = writeln!(
            ops,
            "-1 0 0 -1 {:.4} {:.4} cm",
            sheet_w - off_x,
            sheet_h - off_y
        );
    } else if off_x.abs() > 1e-6 || off_y.abs() > 1e-6 {
        let _ = writeln!(ops, "1 0 0 1 {off_x:.4} {off_y:.4} cm");
    }

    // Outer registration frame + center fold line (broken cleanly around header, footer,
    // and on Back around the center BACK X / BACK Y scale cluster so dashed lines never
    // strike through numbers or axis titles).
    let _ = writeln!(
        ops,
        "0.5 w {:.3} {:.3} {:.3} {:.3} re S",
        left,
        bottom,
        right - left,
        top - bottom
    );
    let fold_start = -front_y.min(back_y) + 5.5 * MM;
    let fold_end = bottom - MM;
    let fold_lo = hint_top + CLEARANCE;
    let fold_hi = x_ruler.bottom() - RULER_GAP;
    ops.push_str("[3 3] 0 d ");
    if fold_start < fold_end {
        let _ = write!(
            ops,
            "{mid_x:.3} {fold_start:.3} m {mid_x:.3} {fold_end:.3} l "
        );
    }
    if is_back {
        let scale_box = back_scale.bounds(cx, cy);
        if mid_x >= scale_box[0] - CLEARANCE && mid_x <= scale_box[2] + CLEARANCE {
            let gap_lo = (scale_box[1] - CLEARANCE).max(fold_lo);
            let gap_hi = (scale_box[3] + CLEARANCE).min(fold_hi);
            if gap_lo > fold_lo + 0.1 {
                let _ = write!(ops, "{mid_x:.3} {fold_lo:.3} m {mid_x:.3} {gap_lo:.3} l ");
            }
            if fold_hi > gap_hi + 0.1 {
                let _ = write!(ops, "{mid_x:.3} {gap_hi:.3} m {mid_x:.3} {fold_hi:.3} l ");
            }
            ops.push_str("S [] 0 d\n");
        } else {
            let _ = writeln!(
                ops,
                "{mid_x:.3} {fold_lo:.3} m {mid_x:.3} {fold_hi:.3} l S [] 0 d"
            );
        }
    } else {
        let _ = writeln!(
            ops,
            "{mid_x:.3} {fold_lo:.3} m {mid_x:.3} {fold_hi:.3} l S [] 0 d"
        );
    }

    // Asymmetric flip-edge verification corner triangle:
    // Front places a filled wedge in TOP-LEFT; Back places a hollow outline wedge in TOP-RIGHT
    // so when turned horizontally like a book page, both overlap in the exact same physical corner.
    let corner_inset = WEDGE_INSET;
    let tri = WEDGE_SIZE;
    if !is_back {
        let x0 = left + corner_inset;
        let y0 = top - corner_inset;
        let _ = writeln!(
            ops,
            "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l h f",
            x0,
            y0,
            x0 + tri,
            y0,
            x0,
            y0 - tri
        );
        let label_x = x0 + tri + 4.0;
        let _ = writeln!(
            ops,
            "BT /F1 {WEDGE_LABEL_SIZE} Tf {label_x:.3} {:.3} Td ({FRONT_WEDGE_LABEL}) Tj ET",
            y0 - WEDGE_LABEL_DROP
        );
        // The frame's size sits in the same band, flush with its right side.
        let frame = frame_label(right - left, top - bottom);
        let frame_right = right - corner_inset;
        let room =
            frame_right - (label_x + text_width(FRONT_WEDGE_LABEL, WEDGE_LABEL_SIZE) + 2.0 * MM);
        let size = WEDGE_LABEL_SIZE.min(room / text_width(&frame, 1.0));
        let _ = writeln!(
            ops,
            "BT /F1 {size:.2} Tf {:.3} {:.3} Td ({frame}) Tj ET",
            frame_right - text_width(&frame, size),
            y0 - WEDGE_LABEL_DROP
        );
    } else {
        let x0 = right - corner_inset;
        let y0 = top - corner_inset;
        let _ = writeln!(
            ops,
            "0.8 w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l h S",
            x0,
            y0,
            x0 - tri,
            y0,
            x0,
            y0 - tri
        );
        let avail_w = (x0 - tri - left - 6.0).max(40.0);
        let label_fs = (avail_w / (BACK_WEDGE_LABEL.len() as f64 * 0.62)).clamp(4.0, 7.0);
        let label_w = BACK_WEDGE_LABEL.len() as f64 * label_fs * 0.62;
        let label_x = (x0 - tri - label_w - 4.0).max(left + 3.0);
        let _ = writeln!(
            ops,
            "BT /F1 {label_fs:.2} Tf {label_x:.3} {:.3} Td ({BACK_WEDGE_LABEL}) Tj ET",
            y0 - 6.0
        );
    }

    // Center & 4 corner targets.
    // Both faces carry long matching crosshairs so held to light any shift stays
    // parallel while rotation visibly scissors. Graduated single-sided BACK X /
    // BACK Y rulers (0.5 mm ticks) and single-sided corner ticks (1 mm) live on
    // BACK (reading side) so there is zero mental mirroring and zero tick waffle.
    if is_back {
        draw_back_center_scales(&mut ops, face_cx, cy, center_arms, back_scale);
        if corners_fit {
            for &(tx, ty, ix, iy) in &back_corner_specs {
                let arms = corner_arms(ix, iy, corner_out_mm, corner_in_mm);
                draw_back_corner_target(&mut ops, tx, ty, ix, iy, arms, corner_ticks);
            }
        }
    } else {
        draw_front_target(&mut ops, face_cx, cy, center_arms.mirrored(), true);
        if corners_fit {
            for (tx, ty, ix, iy) in [
                (x1, y1, 1.0, 1.0),
                (x2, y1, -1.0, 1.0),
                (x1, y2, 1.0, -1.0),
                (x2, y2, -1.0, -1.0),
            ] {
                let arms = corner_arms(ix, iy, corner_out_mm, corner_in_mm);
                draw_front_target(&mut ops, tx, ty, arms, false);
            }
        }
    }

    if rulers {
        draw_x_ruler(&mut ops, &x_ruler);
        draw_y_ruler(&mut ops, &y_ruler, y_caption);
    }

    let text_x = (left + right - inner_w) * 0.5;
    // A line beside the image shift Y ruler starts after it and shrinks to fit.
    // Below the smallest readable size the title breaks at its middle
    // separator, and its first half moves up into the room below the wedge.
    let mut text_line = |line: &str, size: f64, y: f64| {
        let line = pdf_escape_literal(line);
        let (x, size, lines) = if rulers
            && y + size * CAP_HEIGHT > y_low - CLEARANCE
            && y - 0.21 * size < y_high + CLEARANCE
        {
            let x = text_x.max(y_ruler.right() + CLEARANCE);
            let fit = |lines: &[&str]| {
                let widest = lines.iter().map(|l| text_width(l, 1.0)).fold(0.0, f64::max);
                size.min((right - 5.0 * MM - x) / widest)
            };
            let whole = fit(&[line.as_str()]);
            match line
                .match_indices(TITLE_SEPARATOR)
                .map(|(i, _)| i)
                .min_by_key(|&i| i.abs_diff(line.len() / 2))
            {
                Some(i) if whole < MIN_TEXT_SIZE => {
                    let halves = vec![&line[..i], &line[i + TITLE_SEPARATOR.len()..]];
                    (x, fit(&halves), halves)
                }
                _ => (x, whole, vec![line.as_str()]),
            }
        } else {
            (text_x, size, vec![line.as_str()])
        };
        let rows = lines.len();
        for (row, line) in lines.into_iter().enumerate() {
            let y = y + (rows - 1 - row) as f64 * size * 1.25;
            let _ = writeln!(ops, "BT /F1 {size:.2} Tf {x:.3} {y:.3} Td ({line}) Tj ET");
        }
    };
    let side_title = side_title(spec, is_back);
    let title_fs = (inner_w / (side_title.len() as f64 * 0.61)).min(9.5);
    text_line(&side_title, title_fs, top - 14.0 * MM);
    let (hint_fs, rows) = &hint_rows[usize::from(is_back)];
    for (i, row) in rows.iter().rev().enumerate() {
        let y = bottom + 3.0 * MM + i as f64 * hint_fs * 1.25;
        text_line(row, *hint_fs, y);
    }
    ops.push_str("Q\n");
    ops
}

/// Tick `v` of a fold ruler sits `v` mm from the printed fold line, and its
/// label reads `v`. The crease falls at the paper's middle, so it crosses
/// the ruler at minus the printed image's error: the amount to add.
fn ruler_ticks(reach: i32) -> impl Iterator<Item = (f64, Option<i32>, f64)> {
    (-2 * reach..=2 * reach).map(|half_mm: i32| {
        let label = (half_mm % 2 == 0).then_some(half_mm / 2);
        let reach = match label {
            Some(0) => TICK_HALF[2],
            Some(_) => TICK_HALF[1],
            None => TICK_HALF[0],
        };
        (f64::from(half_mm) * 0.5 * MM, label, reach)
    })
}

fn draw_x_ruler(ops: &mut String, r: &XRuler) {
    let (x0, y) = (r.fold_x, r.base_y);
    let _ = writeln!(
        ops,
        "0.3 w {:.3} {y:.3} m {:.3} {y:.3} l S",
        x0 - ruler_half_span(r.reach),
        x0 + ruler_half_span(r.reach)
    );
    for (dx, label, reach) in ruler_ticks(r.reach) {
        let x = x0 + dx;
        let _ = writeln!(ops, "{x:.3} {:.3} m {x:.3} {:.3} l S", y - reach, y + reach);
        if let Some(mm) = label {
            let text = ruler_label(mm);
            let (font, size) = label_font(mm);
            let base = if mm % 2 == 0 {
                y + TICK_HALF[2] + RULER_GAP
            } else {
                r.bottom()
            };
            let _ = writeln!(
                ops,
                "BT /{font} {size} Tf {:.3} {base:.3} Td ({text}) Tj ET",
                x - label_width(mm) * 0.5
            );
        }
    }
    let fs = r.caption_size;
    let rows = r.caption.len() as f64;
    let first = y + ((rows - 1.0) * fs * 1.25 + fs * CAP_HEIGHT) * 0.5 - fs * CAP_HEIGHT;
    for (i, line) in r.caption.iter().enumerate() {
        let _ = writeln!(
            ops,
            "BT /F1 {fs:.2} Tf {:.3} {:.3} Td ({line}) Tj ET",
            r.caption_x,
            first - i as f64 * fs * 1.25
        );
    }
}

fn draw_y_ruler(ops: &mut String, r: &YRuler, caption: [&str; 2]) {
    let (x, y0) = (r.tick_x, r.half_y);
    let _ = writeln!(
        ops,
        "0.3 w {x:.3} {:.3} m {x:.3} {:.3} l S",
        y0 - ruler_half_span(r.reach),
        y0 + ruler_half_span(r.reach)
    );
    for (dy, label, reach) in ruler_ticks(r.reach) {
        let y = y0 + dy;
        let _ = writeln!(ops, "{:.3} {y:.3} m {:.3} {y:.3} l S", x - reach, x + reach);
        if let Some(mm) = label {
            let text = ruler_label(mm);
            let (font, size) = label_font(mm);
            // Even labels, with the 0, sit outside the ruler; the half-height
            // line runs inward between the odd ones.
            let lx = if mm % 2 == 0 {
                x - TICK_HALF[2] - RULER_GAP - label_width(mm)
            } else {
                x + TICK_HALF[1] + RULER_GAP
            };
            let _ = writeln!(
                ops,
                "BT /{font} {size} Tf {lx:.3} {:.3} Td ({text}) Tj ET",
                y - size * CAP_HEIGHT * 0.5
            );
        }
    }
    let _ = writeln!(
        ops,
        "[1.5 1] 0 d {:.3} {y0:.3} m {:.3} {y0:.3} l S [] 0 d",
        x - TICK_HALF[2],
        r.right()
    );
    let fs = r.caption_size;
    for (i, line) in caption.iter().enumerate() {
        let _ = writeln!(
            ops,
            "BT /F1 {fs:.2} Tf 0 1 -1 0 {:.3} {:.3} Tm ({line}) Tj ET",
            r.caption_x + i as f64 * fs * 1.25,
            r.caption_mid - text_width(line, fs) * 0.5
        );
    }
}

fn pdf_escape_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() => out.push(c),
            _ => out.push('-'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::Content;

    const SHEETS: [(f64, f64); 9] = [
        (100., 100.),
        (100., 210.),
        (210., 100.),
        (148., 105.),
        (105., 148.),
        (210., 297.),
        (297., 210.),
        (279.4, 215.9),
        (215.9, 279.4),
    ];

    fn spec(w: f64, h: f64, centre: (f64, f64), back: (f64, f64)) -> ImpositionSpec {
        ImpositionSpec {
            sheet_width_mm: w,
            sheet_height_mm: h,
            print_offset_x_mm: centre.0,
            print_offset_y_mm: centre.1,
            back_offset_x_mm: back.0,
            back_offset_y_mm: back.1,
            ..Default::default()
        }
    }

    // Undo the printer's turn, keeping each face's translation. Check every
    // path vertex and text origin in upright physical coordinates.
    fn printed_marks(spec: &ImpositionSpec, back: bool, rulers: bool) -> Vec<(f64, f64)> {
        let w = spec.sheet_width_mm * MM;
        let h = spec.sheet_height_mm * MM;
        let ops = side_ops(spec, back, w, h, rulers);
        let (mut scale, mut dx, mut dy) = if back && spec.back_needs_180_rotation() {
            (-1.0, w, h)
        } else {
            (1.0, 0.0, 0.0)
        };
        let mut marks = Vec::new();
        for op in Content::decode(ops.as_bytes()).unwrap().operations {
            let n = |i: usize| f64::from(op.operands[i].as_float().unwrap());
            let point = |x: f64, y: f64| {
                let (x, y) = (scale * x + dx, scale * y + dy);
                assert!(
                    x.min(w - x).min(y).min(h - y) >= 5.0 * MM,
                    "off sheet: {op:?}"
                );
                (x, y)
            };
            match op.operator.as_str() {
                "cm" => {
                    dx += scale * n(4);
                    dy += scale * n(5);
                    scale *= n(0);
                }
                "m" | "l" => marks.push(point(n(0), n(1))),
                "c" => {
                    for i in 0..3 {
                        point(n(2 * i), n(2 * i + 1));
                    }
                }
                "Td" => {
                    point(n(0), n(1));
                }
                "Tm" => {
                    point(n(4), n(5));
                }
                "re" => {
                    point(n(0), n(1));
                    point(n(0) + n(2), n(1) + n(3));
                }
                _ => {}
            }
        }
        marks
    }

    #[test]
    fn calibration_marks_stay_visible_and_register_at_the_full_offset() {
        for (w, h) in SHEETS {
            for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
                for back in [
                    (-25., -25.),
                    (-25., 25.),
                    (25., -25.),
                    (25., 25.),
                    (1.25, -0.75),
                    (0., 0.),
                ] {
                    for centre in [(0., 0.), (5., 5.), (-5., -5.), (5., -5.), (-5., 5.)] {
                        let spec = ImpositionSpec {
                            flip_edge,
                            ..spec(w, h, centre, back)
                        };
                        // Both faces, rulers included, keep a 5 mm border.
                        printed_marks(&spec, false, true);
                        let front = printed_marks(&spec, false, false);
                        let back_marks = printed_marks(&spec, true, false);
                        assert!(!front.is_empty());
                        for (x, y) in front {
                            // The book turn mirrors the wedge, fold and every crosshair on X only.
                            let expected_x = (w + back.0) * MM - x;
                            let expected_y = y + back.1 * MM;
                            assert!(
                                back_marks
                                    .iter()
                                    .any(|&(bx, by)| (bx - expected_x).abs() < 0.01
                                        && (by - expected_y).abs() < 0.01),
                                "missing registration at {expected_x}, {expected_y} for {w} x {h}, {flip_edge:?}, back {back:?}, centre {centre:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A text item's origin, angle, weight and string as drawn in the face's own frame.
    struct Text {
        x: f64,
        y: f64,
        size: f64,
        bold: bool,
        turned: bool,
        text: String,
    }

    impl Text {
        // Helvetica glyphs stay within 0.21 em below and 0.72 em above the baseline.
        fn bounds(&self) -> [f64; 4] {
            let (len, up, down) = (
                if self.bold {
                    bold_text_width(&self.text, self.size)
                } else {
                    text_width(&self.text, self.size)
                },
                CAP_HEIGHT * self.size,
                0.21 * self.size,
            );
            if self.turned {
                [self.x - up, self.y, self.x + down, self.y + len]
            } else {
                [self.x, self.y - down, self.x + len, self.y + up]
            }
        }
    }

    fn face(ops: &str) -> (Vec<[f64; 4]>, Vec<Text>) {
        let mut segments = Vec::new();
        let mut texts = Vec::new();
        let (mut at, mut size, mut bold, mut turned, mut origin) =
            ((0.0, 0.0), 0.0, false, false, (0.0, 0.0));
        for op in Content::decode(ops.as_bytes()).unwrap().operations {
            let n = |i: usize| f64::from(op.operands[i].as_float().unwrap());
            match op.operator.as_str() {
                "m" => at = (n(0), n(1)),
                "l" => {
                    segments.push([at.0, at.1, n(0), n(1)]);
                    at = (n(0), n(1));
                }
                "c" => {
                    let xs = [at.0, n(0), n(2), n(4)];
                    let ys = [at.1, n(1), n(3), n(5)];
                    segments.push([
                        xs.into_iter().fold(f64::INFINITY, f64::min),
                        ys.into_iter().fold(f64::INFINITY, f64::min),
                        xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
                        ys.into_iter().fold(f64::NEG_INFINITY, f64::max),
                    ]);
                    at = (n(4), n(5));
                }
                "re" => {
                    let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                    segments.extend([
                        [x, y, x + w, y],
                        [x, y + h, x + w, y + h],
                        [x, y, x, y + h],
                        [x + w, y, x + w, y + h],
                    ]);
                }
                "Tf" => {
                    bold = matches!(&op.operands[0], lopdf::Object::Name(name) if name == b"F2");
                    size = n(1);
                }
                "Td" => (turned, origin) = (false, (n(0), n(1))),
                "Tm" => (turned, origin) = (n(1) > 0.5, (n(4), n(5))),
                "Tj" => {
                    let text = match &op.operands[0] {
                        lopdf::Object::String(bytes, _) => String::from_utf8_lossy(bytes).into(),
                        other => panic!("text operand {other:?}"),
                    };
                    texts.push(Text {
                        x: origin.0,
                        y: origin.1,
                        size,
                        bold,
                        turned,
                        text,
                    });
                }
                _ => {}
            }
        }
        (
            segments
                .into_iter()
                .map(|[x0, y0, x1, y1]| [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
                .collect(),
            texts,
        )
    }

    /// Whether a number is an image shift X ruler label: those sit in rows across
    /// the vertical crease, while image shift Y labels sit in columns.
    fn in_x_ruler(t: &Text, texts: &[Text]) -> bool {
        let numbered = |o: &&Text| o.text.parse::<i32>().is_ok();
        texts
            .iter()
            .filter(numbered)
            .filter(|o| (o.y - t.y).abs() < 0.01)
            .count()
            > 2
    }

    /// The millimetres the image shift X and Y rulers reach, read from their labels.
    fn ruler_reaches(texts: &[Text]) -> [i32; 2] {
        [true, false].map(|x_ruler| {
            texts
                .iter()
                .filter(|t| t.text.parse::<i32>().is_ok() && in_x_ruler(t, texts) == x_ruler)
                .map(|t| t.text.parse::<i32>().unwrap().abs())
                .max()
                .unwrap()
        })
    }

    fn overlap(a: [f64; 4], b: [f64; 4]) -> bool {
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
            || (a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3])
                && (a[0] == a[2] || a[1] == a[3])
                && (b[0] == b[2] || b[1] == b[3])
    }

    /// Every hint, the offsets the sheet was made with included, prints whole
    /// and keeps clear of every line and every other text on its face.
    #[test]
    fn hints_keep_clear_of_the_targets_and_rulers() {
        for (w, h) in SHEETS {
            for centre in [(0., 0.), (5., 5.), (-5., -5.), (-5., 5.)] {
                for back in [(0., 0.), (15., 15.), (-15., -15.), (25., -25.), (-25., 25.)] {
                    let spec = spec(w, h, centre, back);
                    for is_back in [false, true] {
                        let ctx = format!("{w} x {h}, centre {centre:?}, back {back:?}");
                        let (lines, texts) =
                            face(&side_ops(&spec, is_back, w * MM, h * MM, !is_back));
                        let (hints, made_with) = side_hints(&spec, is_back);
                        let hints: Vec<_> = hints
                            .iter()
                            .map(|h| (*h).to_owned())
                            .chain(made_with)
                            .collect();
                        // Hint lines print from the bottom up.
                        let printed: Vec<_> = texts
                            .iter()
                            .filter(|t| hints.iter().any(|hint| t.text.contains(hint)))
                            .rev()
                            .collect();
                        let joined: Vec<_> = printed.iter().map(|t| t.text.as_str()).collect();
                        assert_eq!(joined.join(" "), hints.join(" "), "{ctx}");
                        let others: Vec<_> = texts
                            .iter()
                            .filter(|t| !printed.iter().any(|p| std::ptr::eq(*p, *t)))
                            .collect();
                        for t in printed {
                            for line in &lines {
                                assert!(
                                    !overlap(t.bounds(), *line),
                                    "{ctx}: {:?} meets {line:?}",
                                    t.text
                                );
                            }
                            for o in &others {
                                assert!(
                                    !overlap(t.bounds(), o.bounds()),
                                    "{ctx}: {:?} meets {:?}",
                                    t.text,
                                    o.text
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// On 100 mm stock a back offset past 15 mm leaves the two rulers no room
    /// beside each other for some corrections; there they may touch. On small
    /// stock (100 x 100, 100 x 210, and 148 x 105 with a large back offset) both
    /// rulers shorten together to keep clear, never below the bound.
    #[test]
    fn fold_rulers_keep_clear_of_the_targets_wedge_title_and_hints() {
        for (w, h) in SHEETS {
            let reach = if w.min(h) < 105.0 { 15.0 } else { 25.0 };
            for back in [(0., 0.), (1., 1.), (-1., -1.), (1., -1.), (-1., 1.)] {
                let back = (back.0 * reach, back.1 * reach);
                for centre in [(0., 0.), (5., 5.), (-5., -5.), (5., -5.), (-5., 5.)] {
                    let spec = spec(w, h, centre, back);
                    let ctx = format!("{w} x {h}, back {back:?}, centre {centre:?}");
                    let (wm, hm) = (w * MM, h * MM);
                    let (others, plain_texts) = face(&side_ops(&spec, false, wm, hm, false));
                    let (all, texts) = face(&side_ops(&spec, false, wm, hm, true));
                    let ruler_lines: Vec<_> = all.iter().filter(|s| !others.contains(s)).collect();
                    // Title and hint lines may move aside for a ruler, and the
                    // title may break in two; match them by wording.
                    let (other_texts, ruler_texts): (Vec<_>, Vec<_>) =
                        texts.iter().partition(|t| {
                            plain_texts.iter().any(|o| {
                                o.text == t.text
                                    || o.text.starts_with(&format!("{}{TITLE_SEPARATOR}", t.text))
                                    || o.text.ends_with(&format!("{TITLE_SEPARATOR}{}", t.text))
                            })
                        });
                    // A ruler spans the bound plus the correction unless the
                    // stock is too small, and never less than the bound.
                    let reach = ruler_reaches(&texts);
                    let labels = reach.iter().map(|r| 2 * *r as usize + 1).sum::<usize>();
                    // Each caption prints whole: the image shift X one in two or three lines.
                    let captions: Vec<_> = ruler_texts
                        .iter()
                        .filter(|t| t.text.parse::<i32>().is_err())
                        .map(|t| t.text.as_str())
                        .collect();
                    assert_eq!(ruler_texts.len() - captions.len(), labels, "{ctx}");
                    let wording = [true, false].map(|x| fold_caption(x, w, h).join(" "));
                    let joined = captions.join(" ");
                    assert!(
                        wording.iter().all(|c| joined.contains(c.as_str()))
                            && joined.len() == wording[0].len() + wording[1].len() + 1,
                        "{ctx}: {captions:?}"
                    );
                    for (got, c) in reach.into_iter().zip([centre.0, centre.1]) {
                        let wanted = ruler_reach_mm(c);
                        assert!(
                            (5..=wanted).contains(&got),
                            "{ctx}: reach {got} of {wanted}"
                        );
                    }
                    for (i, t) in ruler_texts.iter().enumerate() {
                        let b = t.bounds();
                        for o in &others {
                            assert!(!overlap(b, *o), "{ctx}: {:?} meets {o:?}", t.text);
                        }
                        for o in other_texts.iter() {
                            assert!(
                                !overlap(b, o.bounds()),
                                "{ctx}: {:?} {b:?} meets {:?} {:?}",
                                t.text,
                                o.text,
                                o.bounds()
                            );
                        }
                        for u in &ruler_texts[i + 1..] {
                            assert!(
                                !overlap(b, u.bounds()),
                                "{ctx}: {:?} meets {:?}",
                                t.text,
                                u.text
                            );
                        }
                        for line in &ruler_lines {
                            assert!(
                                !overlap(b, **line),
                                "{ctx}: {:?} meets ruler {line:?}",
                                t.text
                            );
                        }
                    }
                    for line in &ruler_lines {
                        for o in &others {
                            assert!(!overlap(**line, *o), "{ctx}: ruler {line:?} meets {o:?}");
                        }
                    }
                }
            }
        }
    }

    /// Simulate a printer that shifts the front image by `error`. Folding the
    /// paper creases its true middle, so the label under the crease, added to
    /// the current correction, gives the correction that cancels the error.
    #[test]
    fn the_label_under_each_crease_is_the_value_to_add() {
        for (w, h) in [(297., 210.), (210., 297.), (100., 100.), (279.4, 215.9)] {
            for centre in [(0., 0.), (1.5, -2.5), (-5., 5.), (2.5, 0.5)] {
                // A correction lengthens each ruler, past 5 mm for any but 0.
                let spec0 = spec(w, h, centre, (0., 0.));
                let reach = ruler_reaches(&face(&side_ops(&spec0, false, w * MM, h * MM, true)).1);
                for reading in -reach[0].max(reach[1])..=reach[0].max(reach[1]) {
                    let on_ruler =
                        reach.map(|r| (reading.abs() <= r).then_some(f64::from(reading)));
                    let reading = f64::from(reading);
                    // The printed image lands `error` mm off on the paper.
                    let error = (-reading - centre.0, -reading - centre.1);
                    let spec = spec(w, h, centre, (0., 0.));
                    let (lines, texts) = face(&side_ops(&spec, false, w * MM, h * MM, true));
                    let on_paper = |(x, y): (f64, f64)| {
                        (x / MM + centre.0 + error.0, y / MM + centre.1 + error.1)
                    };
                    let mut found = [None, None];
                    for t in texts.iter().filter(|t| t.text.parse::<i32>().is_ok()) {
                        let [x0, y0, x1, y1] = t.bounds();
                        let mid = on_paper(((x0 + x1) * 0.5, (y0 + y1) * 0.5 + 0.105 * t.size));
                        let value: f64 = t.text.parse().unwrap();
                        let (axis, at, crease) = if in_x_ruler(t, &texts) {
                            (0, mid.0, w * 0.5)
                        } else {
                            (
                                1,
                                on_paper((0.0, t.y + CAP_HEIGHT * t.size * 0.5)).1,
                                h * 0.5,
                            )
                        };
                        if (at - crease).abs() < 0.01 {
                            assert!(found[axis].is_none(), "two labels under one crease");
                            found[axis] = Some(value);
                            // A major tick runs through the label's centre line.
                            let tick = lines.iter().any(|&[a, b, c, d]| {
                                let p = on_paper((a, b));
                                let q = on_paper((c, d));
                                if axis == 0 {
                                    a == c && (p.0 - crease).abs() < 0.01 && (q.1 - p.1) >= 2.1
                                } else {
                                    b == d && (p.1 - crease).abs() < 0.01 && (q.0 - p.0) >= 2.1
                                }
                            });
                            assert!(tick, "{w} x {h}: label {value} has no tick");
                        }
                    }
                    let ctx = format!("{w} x {h}, centre {centre:?}, error {error:?}");
                    assert_eq!(found, on_ruler, "{ctx}");
                }
            }
        }
    }

    /// A printer can drop or refuse text set below 3 pt, so every caption,
    /// label and hint stays readable on any stock at any offset.
    #[test]
    fn every_text_on_the_sheet_is_at_least_3_pt() {
        for (w, h) in SHEETS {
            for back in [
                (0., 0.),
                (25., 0.),
                (-25., 0.),
                (0., 25.),
                (0., -25.),
                (25., 25.),
                (-25., -25.),
                (25., -25.),
                (-25., 25.),
            ] {
                for centre in [(0., 0.), (5., 5.), (-5., -5.), (5., -5.), (-5., 5.)] {
                    let spec = spec(w, h, centre, back);
                    for is_back in [false, true] {
                        let (_, texts) = face(&side_ops(&spec, is_back, w * MM, h * MM, !is_back));
                        for t in texts {
                            assert!(
                                t.size >= MIN_TEXT_SIZE,
                                "{w} x {h}, back {back:?}, centre {centre:?}: {:?} at {} pt",
                                t.text,
                                t.size
                            );
                        }
                    }
                }
            }
        }
    }

    /// Square stock has no long or short edge, so its captions name the fold
    /// by direction.
    #[test]
    fn fold_captions_on_square_stock_name_no_long_or_short_edge() {
        for size in [100., 210.] {
            let spec = spec(size, size, (0., 0.), (0., 0.));
            let (_, texts) = face(&side_ops(&spec, false, size * MM, size * MM, true));
            let words: Vec<_> = texts.iter().map(|t| t.text.as_str()).collect();
            let all = words.join(" ");
            assert!(
                !all.contains("LONG EDGES") && !all.contains("SHORT EDGES"),
                "{all}"
            );
            assert!(
                all.contains("IMAGE SHIFT X") && all.contains("IMAGE SHIFT Y"),
                "{all}"
            );
        }
    }

    /// The front as the printer receives it: its drawing moved by the
    /// correction, then the edge gauges, which the page itself carries.
    fn front_on_page(spec: &ImpositionSpec) -> [(Vec<[f64; 4]>, Vec<Text>); 2] {
        let (w, h) = (spec.sheet_width_mm * MM, spec.sheet_height_mm * MM);
        let (dx, dy) = spec.side_offset_mm(false);
        let (mut lines, mut texts) = face(&side_ops(spec, false, w, h, true));
        for line in &mut lines {
            *line = [
                line[0] + dx * MM,
                line[1] + dy * MM,
                line[2] + dx * MM,
                line[3] + dy * MM,
            ];
        }
        for t in &mut texts {
            (t.x, t.y) = (t.x + dx * MM, t.y + dy * MM);
        }
        [(lines, texts), face(&edge_gauge_ops(spec, w, h))]
    }

    /// On stock with room, each gauge runs from the paper edge in 10 whole
    /// millimetres, ticked every millimetre and labelled at 5 and 10.
    #[test]
    fn edge_gauges_start_at_the_paper_edge_and_tick_every_millimetre() {
        for (w, h) in [(297., 210.), (210., 297.), (279.4, 215.9), (215.9, 279.4)] {
            let spec = spec(w, h, (2., -3.), (1.5, -1.5));
            let gauges = edge_gauges(&spec, w * MM, h * MM);
            let origins: Vec<_> = gauges.iter().map(|g| g.origin).collect();
            assert_eq!(
                origins,
                [
                    (w * MM * 0.25, 0.0),
                    (w * MM * 0.75, h * MM),
                    (0.0, h * MM * 0.75),
                    (w * MM, h * MM * 0.25)
                ],
                "{w} x {h}"
            );
            let (lines, texts) = face(&edge_gauge_ops(&spec, w * MM, h * MM));
            for g in &gauges {
                assert_eq!(g.reach, EDGE_GAUGE_MM, "{w} x {h}");
                let (end_x, end_y) = g.at(10.0);
                let spine = [
                    g.origin.0.min(end_x),
                    g.origin.1.min(end_y),
                    g.origin.0.max(end_x),
                    g.origin.1.max(end_y),
                ];
                let near =
                    |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(p, q)| (p - q).abs() < 0.01);
                assert!(
                    lines.iter().any(|l| near(*l, spine)),
                    "{w} x {h}: spine {spine:?}"
                );
                let on = |l: &[f64; 4], (x, y): (f64, f64)| {
                    l[0] - 0.01 <= x && x <= l[2] + 0.01 && l[1] - 0.01 <= y && y <= l[3] + 0.01
                };
                let ticks = lines
                    .iter()
                    .filter(|l| !near(**l, spine) && (1..=10).any(|mm| on(l, g.at(f64::from(mm)))))
                    .count();
                assert_eq!(ticks, 10, "{w} x {h}");
            }
            let labels: Vec<_> = texts.iter().map(|t| t.text.as_str()).collect();
            assert_eq!(labels, ["5", "10"].repeat(4), "{w} x {h}");
        }
    }

    /// The gauges, the frame's size and every other mark on the front keep
    /// clear of each other on any stock at any offset. Each gauge stops before
    /// the frame, and the frame's printed size is the one the sheet states.
    #[test]
    fn edge_gauges_and_the_frame_size_keep_clear_of_the_front() {
        for (w, h) in SHEETS.into_iter().chain([(297., 420.), (420., 297.)]) {
            for back in [(0., 0.), (25., 25.), (-25., -25.), (25., -25.), (-25., 25.)] {
                for centre in [(0., 0.), (5., 5.), (-5., -5.), (5., -5.)] {
                    let spec = spec(w, h, centre, back);
                    let ctx = format!("{w} x {h}, back {back:?}, centre {centre:?}");
                    let [(lines, texts), (gauge_lines, gauge_texts)] = front_on_page(&spec);
                    // The frame is the first path drawn.
                    let frame = [lines[0][0], lines[0][1], lines[0][2], lines[2][3]];
                    let size = frame_label(frame[2] - frame[0], frame[3] - frame[1]);
                    let label = texts
                        .iter()
                        .find(|t| t.text.starts_with("Measure the frame"))
                        .expect("frame size");
                    assert_eq!(label.text, size, "{ctx}");
                    assert!(label.size >= MIN_TEXT_SIZE, "{ctx}");
                    for t in texts.iter().filter(|t| !std::ptr::eq(*t, label)) {
                        assert!(
                            !overlap(label.bounds(), t.bounds()),
                            "{ctx}: frame size meets {:?}",
                            t.text
                        );
                    }
                    for l in &lines {
                        assert!(
                            !overlap(label.bounds(), *l),
                            "{ctx}: frame size meets {l:?}"
                        );
                    }
                    for g in edge_gauges(&spec, w * MM, h * MM) {
                        assert!(
                            (EDGE_GAUGE_MIN_MM..=EDGE_GAUGE_MM).contains(&g.reach),
                            "{ctx}"
                        );
                    }
                    let gauge_boxes = gauge_lines
                        .iter()
                        .copied()
                        .chain(gauge_texts.iter().map(Text::bounds));
                    for b in gauge_boxes {
                        let page = [-0.01, -0.01, w * MM + 0.01, h * MM + 0.01];
                        assert!(
                            b[0] >= page[0]
                                && b[1] >= page[1]
                                && b[2] <= page[2]
                                && b[3] <= page[3],
                            "{ctx}: {b:?} off the page"
                        );
                        for l in &lines {
                            assert!(!overlap(b, *l), "{ctx}: gauge {b:?} meets {l:?}");
                        }
                        for t in &texts {
                            assert!(
                                !overlap(b, t.bounds()),
                                "{ctx}: gauge {b:?} meets {:?}",
                                t.text
                            );
                        }
                    }
                }
            }
        }
    }

    /// A back offset of minus zero reads +0.00, like the front's correction.
    #[test]
    fn sheet_titles_and_hints_print_a_negative_zero_as_plus_zero() {
        let spec = spec(210., 297., (-0.0, -0.0), (-0.0, -0.0));
        for is_back in [false, true] {
            let title = side_title(&spec, is_back);
            assert!(!title.contains("-0.00"), "{title}");
        }
        assert_eq!(
            side_hints(&spec, false).1.as_deref(),
            Some("Made with Image shift X +0.00, Y +0.00; Back X +0.00, Y +0.00 mm.")
        );
    }

    #[test]
    fn fold_captions_name_the_edges_that_meet() {
        assert_eq!(
            fold_caption(true, 297., 210.)[0],
            "FOLD SHORT EDGES TOGETHER:"
        );
        assert_eq!(
            fold_caption(false, 297., 210.)[0],
            "FOLD LONG EDGES TOGETHER:"
        );
        assert_eq!(
            fold_caption(true, 210., 297.)[0],
            "FOLD LONG EDGES TOGETHER:"
        );
        assert_eq!(
            fold_caption(false, 210., 297.)[0],
            "FOLD SHORT EDGES TOGETHER:"
        );
    }

    /// Every Back label (title, wedge, scale numbers, axis titles, hints) stays
    /// disjoint from every other Back text and every Back stroke/circle/tick
    /// across all stock sizes and offset extremes.
    #[test]
    fn back_texts_stay_clear_of_all_strokes_and_each_other() {
        for (w, h) in SHEETS {
            for centre in [(0., 0.), (5., 5.), (-5., -5.), (5., -5.), (-5., 5.)] {
                for back in [
                    (0., 0.),
                    (15., 15.),
                    (-15., -15.),
                    (25., 25.),
                    (-25., -25.),
                    (25., -25.),
                    (-25., 25.),
                ] {
                    let spec = spec(w, h, centre, back);
                    let ctx = format!("{w} x {h}, centre {centre:?}, back {back:?}");
                    let (lines, texts) = face(&side_ops(&spec, true, w * MM, h * MM, false));
                    assert!(
                        texts.iter().any(|t| t.text.contains("BACK X")),
                        "{ctx}: missing BACK X axis title"
                    );
                    assert!(
                        texts.iter().any(|t| t.text.contains("BACK Y")),
                        "{ctx}: missing BACK Y axis title"
                    );
                    for (i, t) in texts.iter().enumerate() {
                        let b = t.bounds();
                        for l in &lines {
                            assert!(
                                !overlap(b, *l),
                                "{ctx}: {:?} {b:?} overlaps stroke {l:?}",
                                t.text
                            );
                        }
                        for u in &texts[i + 1..] {
                            assert!(
                                !overlap(b, u.bounds()),
                                "{ctx}: {:?} {b:?} overlaps {:?} {:?}",
                                t.text,
                                u.text,
                                u.bounds()
                            );
                        }
                    }
                }
            }
        }
    }

    /// On standard bookbinding stock (A4 & US Letter, both orientations),
    /// shifting Front by ANY duplex error within the full scale range
    /// (±10 mm at center, ±5 mm at corners) still leaves Front's vertical and
    /// horizontal lines slicing cleanly across both BACK X and BACK Y tick bars.
    #[test]
    fn front_crosshairs_still_slice_back_scales_under_full_scale_drift() {
        for (w, h) in [(297., 210.), (210., 297.), (279.4, 215.9), (215.9, 279.4)] {
            let spec = spec(w, h, (0., 0.), (0., 0.));
            let (wm, hm) = (w * MM, h * MM);
            let (front_lines, _) = face(&side_ops(&spec, false, wm, hm, false));
            let (cx, cy) = (wm * 0.5, hm * 0.5);
            // Mirror Front lines into Back's upright reading frame.
            let mirrored: Vec<[f64; 4]> = front_lines
                .into_iter()
                .map(|[x0, y0, x1, y1]| {
                    let (mx0, mx1) = (wm - x1, wm - x0);
                    [mx0.min(mx1), y0, mx0.max(mx1), y1]
                })
                .collect();

            // Center crosshair lines passing through (cx, cy).
            let center_h = mirrored
                .iter()
                .find(|l| {
                    (l[1] - cy).abs() < 0.01 && (l[3] - cy).abs() < 0.01 && l[2] - l[0] > 40.0 * MM
                })
                .expect("long center horizontal crosshair");
            let center_v = mirrored
                .iter()
                .find(|l| {
                    (l[0] - cx).abs() < 0.01 && (l[2] - cx).abs() < 0.01 && l[3] - l[1] > 40.0 * MM
                })
                .expect("long center vertical crosshair");

            let full = BackCenterScale::TIERS[0];
            let back_x_top = cy - full.bar_x_off_mm * MM;
            let back_x_bot = back_x_top - full.tick_zero_mm * MM;
            let back_y_left = cx + full.bar_y_off_mm * MM;
            let back_y_right = back_y_left + full.tick_zero_mm * MM;

            for dx in [-10.0, -5.0, 0.0, 5.0, 10.0] {
                for dy in [-10.0, -5.0, 0.0, 5.0, 10.0] {
                    // Shifted Front vertical line must span the entire height of BACK X ticks.
                    let v_lo = center_v[1] + dy * MM;
                    let v_hi = center_v[3] + dy * MM;
                    assert!(
                        v_lo <= back_x_bot && v_hi >= back_x_top,
                        "{w}x{h} drift ({dx}, {dy}): vertical arm [{v_lo}, {v_hi}] misses BACK X [{back_x_bot}, {back_x_top}]"
                    );
                    // Shifted Front horizontal line must span the entire width of BACK Y ticks.
                    let h_lo = center_h[0] + dx * MM;
                    let h_hi = center_h[2] + dx * MM;
                    assert!(
                        h_lo <= back_y_left && h_hi >= back_y_right,
                        "{w}x{h} drift ({dx}, {dy}): horizontal arm [{h_lo}, {h_hi}] misses BACK Y [{back_y_left}, {back_y_right}]"
                    );
                }
            }

            // All 4 corner crosshairs must survive full ±5 mm corner drift across both corner bars.
            let [left, right, bottom, top] = registration_frame(&spec, wm, hm);
            let ct = CornerTicks::for_inward_arm(MAX_CORNER_IN_ARM_MM);
            for (tx, ty, ix, iy) in [
                (left + 18.0 * MM, bottom + 22.0 * MM, 1.0, 1.0),
                (right - 18.0 * MM, bottom + 22.0 * MM, -1.0, 1.0),
                (left + 18.0 * MM, top - 26.0 * MM, 1.0, -1.0),
                (right - 18.0 * MM, top - 26.0 * MM, -1.0, -1.0),
            ] {
                let ch = mirrored
                    .iter()
                    .find(|l| {
                        (l[1] - ty).abs() < 0.01
                            && (l[3] - ty).abs() < 0.01
                            && l[0] < tx
                            && l[2] > tx
                    })
                    .expect("corner horizontal crosshair");
                let cv = mirrored
                    .iter()
                    .find(|l| {
                        (l[0] - tx).abs() < 0.01
                            && (l[2] - tx).abs() < 0.01
                            && l[1] < ty
                            && l[3] > ty
                    })
                    .expect("corner vertical crosshair");
                let cx_a = ty + iy * ct.bar_x_off_mm * MM;
                let cx_b = ty + iy * (ct.bar_x_off_mm + ct.tick_zero_mm) * MM;
                let (cx_lo, cx_hi) = (cx_a.min(cx_b), cx_a.max(cx_b));
                let cy_a = tx + ix * ct.bar_y_off_mm * MM;
                let cy_b = tx + ix * (ct.bar_y_off_mm + ct.tick_zero_mm) * MM;
                let (cy_lo, cy_hi) = (cy_a.min(cy_b), cy_a.max(cy_b));

                for dx in [-5.0, 0.0, 5.0] {
                    for dy in [-5.0, 0.0, 5.0] {
                        assert!(
                            cv[1] + dy * MM <= cx_lo && cv[3] + dy * MM >= cx_hi,
                            "{w}x{h} corner ({tx},{ty}) drift ({dx},{dy}): vertical misses corner X bar"
                        );
                        assert!(
                            ch[0] + dx * MM <= cy_lo && ch[2] + dx * MM >= cy_hi,
                            "{w}x{h} corner ({tx},{ty}) drift ({dx},{dy}): horizontal misses corner Y bar"
                        );
                    }
                }
            }
        }
    }
}
