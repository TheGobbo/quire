use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, Stream};

use crate::model::{FlipEdge, ImpositionSpec, QUIRE_VERSION};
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
        Object::Dictionary(build_viewer_preferences(spec)),
    );
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::with_capacity(8192);
    doc.save_to(&mut out)?;
    Ok(out)
}

fn build_calibration_side_ops(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_w: f64,
    sheet_h: f64,
) -> String {
    let mut ops = String::with_capacity(3072);
    let cx = sheet_w * 0.5;
    let cy = sheet_h * 0.5;
    let margin = 15.0 * MM_TO_PT;
    let back_rot_180 = spec.back_needs_180_rotation();

    ops.push_str("q 0 0 0 RG 0 0 0 rg\n");

    if is_back {
        let off_x = spec.back_offset_x_mm * MM_TO_PT;
        let off_y = spec.back_offset_y_mm * MM_TO_PT;
        if back_rot_180 {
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
        margin,
        margin,
        sheet_w - 2.0 * margin,
        sheet_h - 2.0 * margin
    );
    let fold_bot_end = margin + 12.0 * MM_TO_PT;
    let fold_top_start = sheet_h - margin - 14.0 * MM_TO_PT;
    let _ = writeln!(
        ops,
        "[3 3] 0 d {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S [] 0 d",
        cx,
        5.5 * MM_TO_PT,
        cx,
        margin - 1.0 * MM_TO_PT,
        cx,
        fold_bot_end,
        cx,
        fold_top_start
    );

    // Asymmetric flip-edge verification corner triangle:
    // Front places a filled wedge in TOP-LEFT; Back places a hollow outline wedge in TOP-RIGHT
    // so when turned horizontally like a book page, both overlap in the exact same physical corner.
    let corner_inset = margin + 3.0 * MM_TO_PT;
    let tri = 8.0 * MM_TO_PT;
    if !is_back {
        let x0 = corner_inset;
        let y0 = sheet_h - corner_inset;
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
        let x0 = sheet_w - corner_inset;
        let y0 = sheet_h - corner_inset;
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
        let avail_w = (x0 - tri - margin - 6.0).max(40.0);
        let label_fs = (avail_w / (back_label.len() as f64 * 0.62)).clamp(4.0, 7.0);
        let label_w = back_label.len() as f64 * label_fs * 0.62;
        let label_x = (x0 - tri - label_w - 4.0).max(margin + 3.0);
        let _ = writeln!(
            ops,
            "BT /F1 {label_fs:.2} Tf {label_x:.3} {:.3} Td ({back_label}) Tj ET",
            y0 - 6.0
        );
    }

    // Center & 4 corner crosshairs.
    // Graduated 0.5 mm / 1.0 mm ticks and +X/+Y arrows live on BACK (reading side) so there is
    // ZERO mental mirroring across the paper; FRONT draws the clean alignment square.
    let targets = [
        (cx, cy, 20.0),
        (margin + 18.0 * MM_TO_PT, margin + 22.0 * MM_TO_PT, 10.0),
        (
            sheet_w - margin - 18.0 * MM_TO_PT,
            margin + 22.0 * MM_TO_PT,
            10.0,
        ),
        (
            margin + 18.0 * MM_TO_PT,
            sheet_h - margin - 26.0 * MM_TO_PT,
            10.0,
        ),
        (
            sheet_w - margin - 18.0 * MM_TO_PT,
            sheet_h - margin - 26.0 * MM_TO_PT,
            10.0,
        ),
    ];

    for (t_idx, (tx, ty, arm_mm)) in targets.into_iter().enumerate() {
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
                // Clear +X / +Y axis labels on the center target at ±5mm and ±10mm (read directly on BACK upright).
                let five = 5.0 * MM_TO_PT;
                let ten = 10.0 * MM_TO_PT;
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+5mm) Tj ET",
                    tx + five - 6.0,
                    ty + 8.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+10mm +X) Tj ET",
                    tx + ten + 2.0,
                    ty + 3.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-5mm) Tj ET",
                    tx - five - 9.0,
                    ty + 8.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-10mm) Tj ET",
                    tx - ten - 24.0,
                    ty + 3.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+5mm) Tj ET",
                    tx + 8.0,
                    ty + five - 2.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+10mm +Y) Tj ET",
                    tx + 4.0,
                    ty + ten + 2.5
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-5mm) Tj ET",
                    tx + 8.0,
                    ty - five - 2.5
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-10mm) Tj ET",
                    tx + 4.0,
                    ty - ten - 8.5
                );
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

    let flip_label = match (spec.flip_edge, back_rot_180) {
        (FlipEdge::ShortEdge, false) => "SHORT-EDGE DUPLEX (landscape standard)",
        (FlipEdge::ShortEdge, true) => "SHORT-EDGE DUPLEX (portrait: back rotated 180 deg)",
        (FlipEdge::LongEdge, false) => "LONG-EDGE DUPLEX (portrait standard)",
        (FlipEdge::LongEdge, true) => "LONG-EDGE DUPLEX (landscape: back rotated 180 deg)",
    };
    let side_title = if is_back {
        format!(
            "QUIRE {} CALIBRATION - BACK (READ THIS SIDE UPRIGHT)  |  offset X={:+.2}mm Y={:+.2}mm",
            QUIRE_VERSION, spec.back_offset_x_mm, spec.back_offset_y_mm
        )
    } else {
        format!(
            "QUIRE {} CALIBRATION - FRONT  |  {}",
            QUIRE_VERSION, flip_label
        )
    };
    let hint = if is_back {
        "Hold to light with BACK facing you upright. Read residual FRONT square offset on BACK ticks (minor=0.5mm, major=1mm, range +-10mm) and ADD it to your current back_offset_x_mm / back_offset_y_mm."
    } else {
        match (spec.flip_edge, back_rot_180) {
            (FlipEdge::ShortEdge, false) => {
                "Print 1:1 Actual Size with SHORT-EDGE duplex. Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::ShortEdge, true) => {
                "Print 1:1 Actual Size with SHORT-EDGE duplex (back pre-rotated 180 deg). Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::LongEdge, false) => {
                "Print 1:1 Actual Size with LONG-EDGE duplex. Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::LongEdge, true) => {
                "Print 1:1 Actual Size with LONG-EDGE duplex (back pre-rotated 180 deg). Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
        }
    };

    // Scale title & hint cleanly to fit narrow or portrait sheets (down to 100x100 mm) without clipping.
    let inner_w = (sheet_w - 2.0 * margin - 12.0 * MM_TO_PT).max(40.0);
    let title_fs = (inner_w / (side_title.len().max(1) as f64 * 0.56)).clamp(4.0, 9.5);
    let text_x = margin + 6.0 * MM_TO_PT;
    let _ = writeln!(
        ops,
        "BT /F1 {title_fs:.2} Tf {text_x:.3} {:.3} Td ({}) Tj ET",
        sheet_h - margin - 14.5 * MM_TO_PT,
        pdf_escape_literal(&side_title)
    );
    let hint_lines = wrap_calibration_text(hint, inner_w, 7.5);
    let max_line_len = hint_lines.iter().map(String::len).max().unwrap_or(1);
    let hint_fs = (inner_w / (max_line_len as f64 * 0.52)).clamp(3.8, 7.5);
    let line_gap = hint_fs * 1.25;
    for (li, line) in hint_lines.iter().enumerate() {
        let y = margin + 4.5 * MM_TO_PT + ((hint_lines.len() - 1 - li) as f64) * line_gap;
        let _ = writeln!(
            ops,
            "BT /F1 {hint_fs:.2} Tf {text_x:.3} {y:.3} Td ({}) Tj ET",
            pdf_escape_literal(line)
        );
    }

    ops.push_str("Q\n");
    ops
}

fn wrap_calibration_text(text: &str, max_width_pt: f64, target_fs: f64) -> Vec<String> {
    let single_w = text.len() as f64 * target_fs * 0.52;
    if single_w <= max_width_pt {
        return vec![text.to_string()];
    }
    let max_chars = ((max_width_pt / (target_fs * 0.52)).floor() as usize).max(36);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > max_chars && lines.len() < 2 {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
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
