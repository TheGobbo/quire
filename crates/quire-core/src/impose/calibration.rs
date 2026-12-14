use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, Stream};

use crate::model::{DuplexMode, FlipEdge, ImpositionSpec, QUIRE_VERSION};
use crate::pdf::ImposeError;

use super::MM_TO_PT;
use super::render::build_viewer_preferences;

/// Generates a 1-sheet (2-page: Front + Back) duplex alignment calibration PDF.
///
/// Print duplex with your normal settings, fold or hold up to a window/light source,
/// and read the exact X/Y registration error in 0.5mm ticks to set `back_offset_x_mm`
/// and `back_offset_y_mm`.
pub fn generate_calibration_sheet_pdf(spec: &ImpositionSpec) -> Result<Vec<u8>, ImposeError> {
    let mut doc = Document::with_version("1.5");
    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;

    // Built-in standard PDF Type1 Helvetica (zero external font bytes needed).
    let mut font_dict = Dictionary::new();
    font_dict.set("Type", Object::Name(b"Font".to_vec()));
    font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    let font_id = doc.add_object(Object::Dictionary(font_dict));

    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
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
        Object::Dictionary(build_viewer_preferences(
            DuplexMode::Duplex,
            spec.flip_edge,
            spec.page_direction,
        )),
    );
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::with_capacity(8192);
    doc.save_to(&mut out)?;
    Ok(out)
}

const RULER_CLEARANCE: f64 = 32.0 * MM_TO_PT;

// Intersect the sheet with its translated back in upright coordinates. The
// smallest overlap is 75 mm (100 mm stock, 25 mm offset). Keep a 64 mm
// frame for the ruler and text bands, leaving at least 5.5 mm at each edge.
fn registration_span(length: f64, offset: f64) -> (f64, f64) {
    let margin = (15.0 * MM_TO_PT).min((length - offset.abs()) * 0.5 - RULER_CLEARANCE);
    (
        margin + (-offset).max(0.0),
        length - margin - offset.max(0.0),
    )
}

fn build_calibration_side_ops(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_w: f64,
    sheet_h: f64,
) -> String {
    let mut ops = String::with_capacity(3072);
    let off_x = spec.back_offset_x_mm * MM_TO_PT;
    let off_y = spec.back_offset_y_mm * MM_TO_PT;
    let (left, right) = registration_span(sheet_w, off_x);
    let (bottom, top) = registration_span(sheet_h, off_y);
    let cx = sheet_w * 0.5;
    let cy = (sheet_h * 0.5)
        .max(bottom + RULER_CLEARANCE)
        .min(top - RULER_CLEARANCE);
    let room_x = (cx - left).min(right - cx) / MM_TO_PT;
    let room_y = (cy - bottom).min(top - cy) / MM_TO_PT;

    // A book turn mirrors X only. Move the matching front marks with the
    // frame so the distance to their back counterparts is still the full offset.
    let (left, right) = if is_back {
        (left, right)
    } else {
        (sheet_w - right, sheet_w - left)
    };

    ops.push_str("q 0 0 0 RG 0 0 0 rg\n");

    if is_back {
        if spec.back_needs_180_rotation() {
            let _ = writeln!(
                ops,
                "-1 0 0 -1 {:.4} {:.4} cm",
                sheet_w - off_x,
                sheet_h - off_y
            );
        } else if off_x.abs() > 1e-6 || off_y.abs() > 1e-6 {
            let _ = writeln!(ops, "1 0 0 1 {:.4} {:.4} cm", off_x, off_y);
        }
    }

    // Outer registration frame + center fold line (broken cleanly around header & footer text bands).
    let _ = writeln!(
        ops,
        "0.5 w {:.3} {:.3} {:.3} {:.3} re S",
        left,
        bottom,
        right - left,
        top - bottom
    );
    let fold_start = (-off_y).max(0.0) + 5.5 * MM_TO_PT;
    let fold_end = bottom - MM_TO_PT;
    ops.push_str("[3 3] 0 d ");
    if fold_start < fold_end {
        let _ = write!(ops, "{cx:.3} {fold_start:.3} m {cx:.3} {fold_end:.3} l ");
    }
    let _ = writeln!(
        ops,
        "{cx:.3} {:.3} m {cx:.3} {:.3} l S [] 0 d",
        bottom + 12.0 * MM_TO_PT,
        top - 16.5 * MM_TO_PT
    );

    // Asymmetric flip-edge verification corner triangle:
    // Front places a filled wedge in TOP-LEFT; Back places a hollow outline wedge in TOP-RIGHT
    // so when turned horizontally like a book page, both overlap in the exact same physical corner.
    let corner_inset = 3.0 * MM_TO_PT;
    let tri = 8.0 * MM_TO_PT;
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
        let _ = writeln!(
            ops,
            "BT /F1 7 Tf {:.3} {:.3} Td (FRONT TOP-LEFT) Tj ET",
            x0 + tri + 4.0,
            y0 - 6.0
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
        let back_label = "BACK: MUST OVERLAP FRONT WEDGE";
        let avail_w = (x0 - tri - left - 6.0).max(40.0);
        let label_fs = (avail_w / (back_label.len() as f64 * 0.62)).clamp(4.0, 7.0);
        let label_w = back_label.len() as f64 * label_fs * 0.62;
        let label_x = (x0 - tri - label_w - 4.0).max(left + 3.0);
        let _ = writeln!(
            ops,
            "BT /F1 {label_fs:.2} Tf {label_x:.3} {:.3} Td ({back_label}) Tj ET",
            y0 - 6.0
        );
    }

    // Center & 4 corner crosshairs.
    // Graduated 0.5 mm / 1.0 mm ticks and +X/+Y arrows live on BACK (reading side) so there is
    // ZERO mental mirroring across the paper; FRONT draws the clean alignment square.
    let arm_mm = 20.0_f64.min(room_x - 1.5).min(room_y - 17.0);
    let x1 = left + 18.0 * MM_TO_PT;
    let x2 = right - 18.0 * MM_TO_PT;
    let y1 = bottom + 22.0 * MM_TO_PT;
    let y2 = top - 26.0 * MM_TO_PT;
    // On short stock leave a gap between arms without shortening the 5 mm scales.
    let corner_arm_mm = ((y2 - y1) * 0.5 / MM_TO_PT - 1.0).min(10.0);
    let targets = [
        (cx, cy, arm_mm),
        (x1, y1, corner_arm_mm),
        (x2, y1, corner_arm_mm),
        (x1, y2, corner_arm_mm),
        (x2, y2, corner_arm_mm),
    ];

    // Keep all four auxiliary targets clear of the fold and central ruler labels.
    let clear_x = room_x - 18.0 - corner_arm_mm;
    let clear_y = (cy - y1).min(y2 - cy) / MM_TO_PT - corner_arm_mm;
    let corners_fit = clear_x >= 1.0 && (clear_x >= 24.0 || clear_y >= 21.0);
    for (t_idx, (tx, ty, arm_mm)) in targets.into_iter().enumerate() {
        if t_idx != 0 && !corners_fit {
            break;
        }
        let arm = arm_mm * MM_TO_PT;
        let _ = writeln!(
            ops,
            "0.5 w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
            tx - arm,
            ty,
            tx + arm,
            ty,
            tx,
            ty - arm,
            tx,
            ty + arm
        );
        if is_back {
            let max_step = if t_idx == 0 { 20i32 } else { 10i32 };
            for step in -max_step..=max_step {
                if step == 0 {
                    continue;
                }
                let d = (step as f64) * 0.5 * MM_TO_PT;
                let five_mm = step % 10 == 0;
                let major = step % 2 == 0;
                let lw = if five_mm {
                    0.65
                } else if major {
                    0.45
                } else {
                    0.25
                };
                let tick = if five_mm {
                    4.0
                } else if major {
                    2.6
                } else {
                    1.4
                } * MM_TO_PT;
                let _ = writeln!(
                    ops,
                    "{lw:.2} w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                    tx + d,
                    ty - tick * 0.5,
                    tx + d,
                    ty + tick * 0.5,
                    tx - tick * 0.5,
                    ty + d,
                    tx + tick * 0.5,
                    ty + d
                );
            }
            if t_idx == 0 {
                // Stagger the X and Y labels into separate quadrants so even the
                // innermost pair can be read without covering a half-millimetre tick.
                let label_scale = (room_x / 23.0).min(1.0);
                for (label, x_mm, y_mm) in [
                    ("+5mm", 2.8, -4.6),
                    ("+10mm +X", 10.6, -4.6),
                    ("-5mm", -9.1, 3.0),
                    ("-10mm", -18.5, 3.0),
                    ("+5mm", 3.0, 4.2),
                    ("+10mm +Y", 3.0, 9.2),
                    ("-5mm", -9.1, -5.8),
                    ("-10mm", -10.5, -10.8),
                ] {
                    let _ = writeln!(
                        ops,
                        "BT /F1 {:.2} Tf {:.3} {:.3} Td ({label}) Tj ET",
                        6.5 * label_scale,
                        tx + x_mm * label_scale * MM_TO_PT,
                        ty + y_mm * MM_TO_PT
                    );
                }
            }
        } else {
            let box_r = 2.0 * MM_TO_PT;
            let _ = writeln!(
                ops,
                "0.75 w {:.3} {:.3} {:.3} {:.3} re S",
                tx - box_r,
                ty - box_r,
                box_r * 2.0,
                box_r * 2.0
            );
        }
    }

    let flip_label = match spec.flip_edge {
        FlipEdge::ShortEdge => "SHORT-EDGE DUPLEX",
        FlipEdge::LongEdge => "LONG-EDGE DUPLEX",
    };
    let side_title = if is_back {
        format!(
            "QUIRE {QUIRE_VERSION}  |  BACK  |  X {:+.2} mm   Y {:+.2} mm",
            spec.back_offset_x_mm, spec.back_offset_y_mm
        )
    } else {
        format!("QUIRE {QUIRE_VERSION} CALIBRATION  |  {flip_label}")
    };
    let hints = if is_back {
        [
            "Hold to light with the back upright.",
            "Read the residual offset in 0.5 mm ticks.",
            "ADD it to your current X and Y offsets.",
        ]
    } else {
        [
            "Print both sides at 100% (actual size).",
            "Turn the sheet like a book page.",
            "If the back is upside down, change flip edge.",
        ]
    };

    let inner_w = (right - left - 10.0 * MM_TO_PT).max(60.0 * MM_TO_PT);
    let title_fs = (inner_w / (side_title.len() as f64 * 0.61)).min(9.5);
    let text_x = (left + right - inner_w) * 0.5;
    let _ = writeln!(
        ops,
        "BT /F1 {title_fs:.2} Tf {text_x:.3} {:.3} Td ({}) Tj ET",
        top - 14.0 * MM_TO_PT,
        pdf_escape_literal(&side_title)
    );
    // Wrap between instructions. On the minimum sheet each instruction fits
    // on its own line in the space below the targets.
    let longest = hints.iter().map(|s| s.len()).max().unwrap_or(1) as f64;
    let hint_fs = (inner_w / (longest * 0.53)).min(7.5);
    let per_line = ((inner_w / (hint_fs * 0.53) + 1.0) / (longest + 1.0)).floor() as usize;
    for (i, line) in hints.chunks(per_line.max(1)).rev().enumerate() {
        let y = bottom + 3.0 * MM_TO_PT + i as f64 * hint_fs * 1.25;
        let _ = writeln!(
            ops,
            "BT /F1 {hint_fs:.2} Tf {text_x:.3} {y:.3} Td ({}) Tj ET",
            pdf_escape_literal(&line.join(" "))
        );
    }
    ops.push_str("Q\n");
    ops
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

    // Undo the printer's turn, keeping the registration translation. Check
    // every path vertex and text origin in upright physical coordinates.
    fn printed_marks(spec: &ImpositionSpec, back: bool) -> Vec<(f64, f64)> {
        let w = spec.sheet_width_mm * MM_TO_PT;
        let h = spec.sheet_height_mm * MM_TO_PT;
        let ops = build_calibration_side_ops(spec, back, w, h);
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
                    x.min(w - x).min(y).min(h - y) >= 5.0 * MM_TO_PT,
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
                "Td" => {
                    point(n(0), n(1));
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
        for (w, h) in [
            (100., 100.),
            (100., 210.),
            (210., 100.),
            (210., 297.),
            (279.4, 215.9),
        ] {
            for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
                for (dx, dy) in [
                    (-25., -25.),
                    (-25., 25.),
                    (25., -25.),
                    (25., 25.),
                    (1.25, -0.75),
                ] {
                    let spec = ImpositionSpec {
                        sheet_width_mm: w,
                        sheet_height_mm: h,
                        flip_edge,
                        back_offset_x_mm: dx,
                        back_offset_y_mm: dy,
                        ..Default::default()
                    };
                    let front = printed_marks(&spec, false);
                    let back = printed_marks(&spec, true);
                    assert!(!front.is_empty());
                    for (x, y) in front {
                        // The book turn mirrors the wedge, fold and every crosshair on X only.
                        let expected_x = (w + dx) * MM_TO_PT - x;
                        let expected_y = y + dy * MM_TO_PT;
                        assert!(
                            back.iter().any(|&(bx, by)| (bx - expected_x).abs() < 0.01
                                && (by - expected_y).abs() < 0.01),
                            "missing registration at {expected_x}, {expected_y} for {w} x {h}, {flip_edge:?}, {dx}, {dy}"
                        );
                    }
                }
            }
        }
    }
}
