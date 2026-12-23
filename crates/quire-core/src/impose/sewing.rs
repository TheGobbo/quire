use serde::{Deserialize, Serialize};

use super::geometry::{MarkBox, MarkLine, SheetMarksGeometry, placed_row_vertical_span};
use super::{ImpositionSpec, MM_TO_PT, SewingMarkStyle, SewingMarksMode, SewingMarksSpec};
use crate::diagnostics::{StructuredWarning, WarningDetail};

/// The printed positions of sewing stations, measured from the tail of the trimmed spine.
/// Only interior stations are paired. Their holes straddle the centre by half the tape width.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SewingLayout {
    pub spine_height_mm: f64,
    pub station_centres_mm: Vec<f64>,
    pub tape_width_mm: f64,
}

pub(super) const TICK_PT: f64 = 0.3;

fn mark_height_mm(style: SewingMarkStyle) -> f64 {
    match style {
        SewingMarkStyle::Tick => TICK_PT / MM_TO_PT,
        SewingMarkStyle::Crosshair => 0.84,
        SewingMarkStyle::Ring | SewingMarkStyle::MicroDot => 0.56,
    }
}

impl SewingLayout {
    pub(super) fn for_sheet(sheet: &ImpositionSpec, placed_h_mm: f64) -> Option<Self> {
        let spec = &sheet.sewing_marks;
        if spec.mode == SewingMarksMode::None {
            return None;
        }
        let (tail, head) = placed_row_vertical_span(sheet, 0, placed_h_mm);
        let spine_height_mm = head - tail;
        let count = spec.stations.clamp(2, super::MAX_SEWING_STATIONS);
        let pitch = (spine_height_mm - 2.0 * spec.margin_mm) / (count - 1) as f64;
        let layout = Self {
            spine_height_mm,
            station_centres_mm: (0..count)
                .map(|i| spec.margin_mm + i as f64 * pitch)
                .collect(),
            tape_width_mm: if count > 2 { spec.tape_width_mm } else { 0.0 },
        };

        // A narrower pair would mark a different tape. Reject touching or crossed ink
        // in the requested order, including the space between adjacent pairs.
        // Each PDF coordinate is written to a thousandth of a point.
        let height = mark_height_mm(spec.style) + 0.002 / MM_TO_PT;
        let mut prev = f64::NEG_INFINITY;
        for y in layout.holes() {
            if y - prev <= height {
                return None;
            }
            prev = y;
        }
        Some(layout)
    }

    pub(crate) fn warning(
        spec: &SewingMarksSpec,
        layout: Option<&Self>,
    ) -> Option<StructuredWarning> {
        (spec.mode != SewingMarksMode::None && layout.is_none())
            .then(|| StructuredWarning::from(WarningDetail::SewingMarksSuppressed))
    }

    fn holes(&self) -> impl Iterator<Item = f64> + '_ {
        let half = self.tape_width_mm * 0.5;
        let last = self.station_centres_mm.len() - 1;
        self.station_centres_mm
            .iter()
            .enumerate()
            .flat_map(move |(i, &y)| {
                let paired = i > 0 && i < last && half > 0.0;
                std::iter::once(if paired { y - half } else { y }).chain(paired.then_some(y + half))
            })
    }

    pub(super) fn add_marks(
        &self,
        marks: &mut SheetMarksGeometry,
        style: SewingMarkStyle,
        x: f64,
        tail: f64,
    ) {
        for offset in self.holes() {
            let y = tail + offset;
            let tick = match style {
                SewingMarkStyle::Crosshair => Some((1.4, 0.35)),
                SewingMarkStyle::Tick => Some((1.15, TICK_PT)),
                _ => None,
            };
            if let Some((half, width_pt)) = tick {
                clear_guide_ink(marks, x, y, half, width_pt / MM_TO_PT * 0.5);
                marks.sewing_lines.push(MarkLine {
                    x1: x - half,
                    y1: y,
                    x2: x + half,
                    y2: y,
                    width_pt,
                    styled: false,
                });
            }
            if style != SewingMarkStyle::Tick {
                let size = mark_height_mm(style);
                clear_guide_ink(marks, x, y, size * 0.5, size * 0.5);
                marks.sewing_dots.push(MarkBox {
                    x: x - size * 0.5,
                    y: y - size * 0.5,
                    w: size,
                    h: size,
                });
            }
        }
    }
}

/// Cut a gap in the printed guides, never in the underlying page. A little more
/// than one ring stroke of air keeps a hollow centre visible at print size.
fn clear_guide_ink(marks: &mut SheetMarksGeometry, x: f64, y: f64, rx: f64, ry: f64) {
    let gap = 0.16;
    let (left, right) = (x - rx - gap, x + rx + gap);
    let (low, high) = (y - ry - gap, y + ry + gap);

    // Leave the sides of the bar intact so even a short, densely spaced collation
    // step stays at its original height in the stack.
    for i in (0..marks.collation.len()).rev() {
        let b = &marks.collation[i];
        let (r, t) = (b.x + b.w, b.y + b.h);
        if r <= left || b.x >= right || t <= low || b.y >= high {
            continue;
        }
        let b = marks.collation.swap_remove(i);
        let (bottom, top) = (b.y.max(low), t.min(high));
        for (x, y, w, h) in [
            (b.x, b.y, b.w, bottom - b.y),
            (b.x, top, b.w, t - top),
            (b.x, bottom, left - b.x, top - bottom),
            (right, bottom, r - right, top - bottom),
        ] {
            if w > 0.0 && h > 0.0 {
                marks.collation.push(MarkBox { x, y, w, h });
            }
        }
    }

    // A small end inset can put the station directly on a vertical fold tick.
    for i in (0..marks.fold.len()).rev() {
        let l = &marks.fold[i];
        if l.x1 != l.x2 || l.x1 <= left || l.x1 >= right || l.y2 <= low || l.y1 >= high {
            continue;
        }
        let l = marks.fold.swap_remove(i);
        if l.y1 < low {
            marks.fold.push(MarkLine { y2: low, ..l });
        }
        if l.y2 > high {
            marks.fold.push(MarkLine { y1: high, ..l });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::impose::{compute_imposition_summary, geometry::compute_sheet_marks_mm};

    #[test]
    fn collation_and_fold_ink_never_cover_piercing_sites() {
        for style in [
            SewingMarkStyle::Ring,
            SewingMarkStyle::Tick,
            SewingMarkStyle::Crosshair,
            SewingMarkStyle::MicroDot,
        ] {
            for (margin_mm, sig_index, count) in
                [(24., 0, 4), (15., 6, 7), (8., 0, 4), (22.5, 0, 140)]
            {
                let spec = ImpositionSpec {
                    sewing_marks: SewingMarksSpec {
                        mode: SewingMarksMode::SpineOutside,
                        style,
                        margin_mm,
                        ..Default::default()
                    },
                    collation_marks: true,
                    fold_marks: true,
                    ..Default::default()
                };
                let marks =
                    compute_sheet_marks_mm(&spec, false, sig_index, 0, 4, count, 148., 210.);
                assert!(!marks.collation.is_empty());
                assert!(!marks.fold.is_empty());
                assert_eq!(marks.sewing_dots.len().max(marks.sewing_lines.len()), 5);
                let clear = |x1: f64, y1: f64, x2: f64, y2: f64| {
                    for b in &marks.collation {
                        assert!(
                            b.x >= x2 || b.x + b.w <= x1 || b.y >= y2 || b.y + b.h <= y1,
                            "{style:?} at {margin_mm} mm overlaps {b:?}"
                        );
                    }
                    for l in &marks.fold {
                        assert!(
                            l.x1 >= x2 || l.x2 <= x1 || l.y1 >= y2 || l.y2 <= y1,
                            "{style:?} at {margin_mm} mm overlaps {l:?}"
                        );
                    }
                };
                for d in &marks.sewing_dots {
                    clear(d.x, d.y, d.x + d.w, d.y + d.h);
                }
                for l in &marks.sewing_lines {
                    let half = l.width_pt / MM_TO_PT / 2.;
                    clear(l.x1, l.y1 - half, l.x2, l.y2 + half);
                }
            }
        }
    }

    #[test]
    fn an_active_layout_preserves_both_kettles_and_every_tape_gap() {
        for stations in 2..=crate::impose::MAX_SEWING_STATIONS {
            for margin_mm in [2., 15., 45., 60.] {
                for tape_width_mm in [0., 0.5, 5., 16., 20., 25.] {
                    let spec = ImpositionSpec {
                        sewing_marks: SewingMarksSpec {
                            mode: SewingMarksMode::SpineOutside,
                            stations,
                            margin_mm,
                            tape_width_mm,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let layout =
                        compute_imposition_summary(&spec, Some((148., 210.)), false, 0.1, 4)
                            .sewing_layout;
                    let marks = compute_sheet_marks_mm(&spec, false, 0, 0, 4, 4, 148., 210.);
                    let holes: Vec<_> = marks.sewing_dots.iter().map(|d| d.y + 0.5 * d.h).collect();
                    // Independent bound from the centres of the two closest holes.
                    let pitch = (210. - 2. * margin_mm) / (stations - 1) as f64;
                    let closest = match stations {
                        2 => pitch,
                        3 => pitch - tape_width_mm * 0.5,
                        _ => pitch - tape_width_mm,
                    };
                    let fits = closest > 0.56
                        && (stations == 2 || tape_width_mm == 0. || tape_width_mm > 0.56);
                    assert_eq!(layout.is_some(), fits, "{:?}", spec.sewing_marks);
                    if !fits {
                        assert!(holes.is_empty());
                        continue;
                    }
                    let paired = tape_width_mm > 0.;
                    assert_eq!(
                        holes.len(),
                        if paired { 2 * stations - 2 } else { stations }
                    );
                    assert!((holes[0] - margin_mm).abs() < 1e-8);
                    assert!((holes[holes.len() - 1] - (210. - margin_mm)).abs() < 1e-8);
                    if paired {
                        for [start, end] in holes[1..holes.len() - 1].as_chunks::<2>().0 {
                            assert!((end - start - tape_width_mm).abs() < 1e-8);
                        }
                    }
                }
            }
        }
    }
}
