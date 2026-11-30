use serde::{Deserialize, Serialize};

use crate::model::{
    DEFAULT_PAPER_CALIPER_MM, DuplexMode, ImpositionFormat, ImpositionSpec, MAX_FLYLEAVES,
    MAX_PREVIEW_LOGICAL_PAGES, MAX_SEWING_STATIONS, MAX_SHEETS_PER_SIGNATURE, PagePositioning,
    ScalingMode, SewingMarkStyle, SewingMarksMode, SignaturePlan, SourceRotation,
    TRIM_MIN_MARGIN_MM,
};

use super::MM_TO_PT;
use super::fold::{build_side_cells_from_layout, cell_creep, primary_spine_fold_x};
use super::plan::{parse_page_range, plan_signatures_for_document};

pub(super) fn compute_placement_scale(
    src_w: f64,
    src_h: f64,
    avail_w: f64,
    avail_h: f64,
    mode: ScalingMode,
) -> f64 {
    match mode {
        ScalingMode::Original => {
            if src_w <= avail_w + 0.5 && src_h <= avail_h + 0.5 {
                1.0
            } else {
                (avail_w / src_w).min(avail_h / src_h)
            }
        }
        ScalingMode::Fit => (avail_w / src_w).min(avail_h / src_h),
    }
}

/// Computes the unclamped bottom-left `(px0, py0)` placement origin for one cell.
/// Unit-agnostic (points or millimetres as long as every length shares the same unit) and shared
/// identically by PDF page placement and `compute_sheet_geometry` so preview and PDF cannot drift.
#[allow(clippy::too_many_arguments)]
pub(super) fn cell_origin(
    spec: &ImpositionSpec,
    col: usize,
    row: usize,
    rows: usize,
    cell_w: f64,
    cell_h: f64,
    avail_w: f64,
    avail_h: f64,
    margin: f64,
    placed_w: f64,
    placed_h: f64,
    creep: f64,
) -> (f64, f64) {
    let pair = col / 2;
    let pair_fold_x = (2 * pair + 1) as f64 * cell_w;
    let is_left_of_spine = col.is_multiple_of(2);
    let safe_x0 = if is_left_of_spine {
        pair_fold_x - avail_w
    } else {
        pair_fold_x
    };
    let px0 = match spec.page_positioning {
        PagePositioning::SpineAligned => {
            if is_left_of_spine {
                pair_fold_x - placed_w + creep
            } else {
                pair_fold_x - creep
            }
        }
        PagePositioning::Centered => {
            let base = safe_x0 + (avail_w - placed_w) * 0.5;
            if is_left_of_spine {
                base + creep
            } else {
                base - creep
            }
        }
    };
    let py0 = if rows == 1 {
        margin + (avail_h - placed_h) * 0.5
    } else if spec.page_positioning == PagePositioning::Centered {
        // Mirror across every head fold (even rows upright, odd rows upside-down) so all 2 or 4
        // rows register head-to-head and foot-to-foot with zero vertical offset when folded.
        let safe_y0 = if row.is_multiple_of(2) {
            row as f64 * cell_h + margin
        } else {
            row as f64 * cell_h
        };
        safe_y0 + (avail_h - placed_h) * 0.5
    } else {
        let pair_mid_y = (2 * (row / 2) + 1) as f64 * cell_h;
        if row.is_multiple_of(2) {
            pair_mid_y - placed_h
        } else {
            pair_mid_y
        }
    };
    (px0, py0)
}

/// Computes the sheet-clamped vertical `[bot_y, top_y]` bounds of a placed page in `row` for print marks.
/// Works identically in points or millimetres as long as `cell_h`, `avail_h`, `margin`, and `placed_h`
/// share the same unit.
pub(super) fn placed_row_vertical_span(
    spec: &ImpositionSpec,
    row: usize,
    rows: usize,
    cell_h: f64,
    avail_h: f64,
    margin: f64,
    placed_h: f64,
) -> (f64, f64) {
    let sheet_h = cell_h * rows as f64;
    let (_, raw_bot) = cell_origin(
        spec, 0, row, rows, 0.0, cell_h, 0.0, avail_h, margin, 0.0, placed_h, 0.0,
    );
    let bot = raw_bot.max(0.0);
    let top = (raw_bot + placed_h).min(sheet_h);
    (bot, top)
}

/// Vector stroke segment in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarkLine {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Stroke width in PDF points.
    pub width_pt: f64,
    /// Whether the PDF applies `mark_line_style` dashing to this stroke.
    pub styled: bool,
}

/// Filled rectangle in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarkBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Complete vector print-mark geometry for one sheet side, shared identically by the PDF imposer
/// and the Studio sheet preview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SheetMarksGeometry {
    pub fold: Vec<MarkLine>,
    pub trim: Vec<MarkLine>,
    pub spine_bounds: Vec<MarkLine>,
    pub collation: Vec<MarkBox>,
    pub sewing_lines: Vec<MarkLine>,
    pub sewing_dots: Vec<MarkBox>,
}

/// One placed cell on an imposed sheet side in millimetres (PDF bottom-left origin).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PlacedCellGeometry {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    /// `source_rotation` turn of this page (`-1` = 90° CCW, `0` = upright, `1` = 90° CW).
    #[cfg_attr(feature = "ts-rs", ts(type = "-1 | 0 | 1"))]
    pub quarter_turn: i8,
    /// 1-based page number within the signature.
    pub label: usize,
    /// Placed page rectangle, already clipped to its cell.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Full sheet-side geometry returned to the Studio preview (exact mirror of what `impose_pdf` draws).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SheetGeometry {
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub cols: usize,
    pub rows: usize,
    pub margin: f64,
    pub cells: Vec<PlacedCellGeometry>,
    /// Whole side is turned 180° in the PDF (`back_needs_180_rotation`).
    pub rotate_180: bool,
    pub off_x: f64,
    pub off_y: f64,
    pub vertical_folds: Vec<f64>,
    pub horizontal_folds: Vec<f64>,
    pub marks: SheetMarksGeometry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FeedTokenKind {
    Front,
    Back,
    Gap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct FeedToken {
    pub kind: FeedTokenKind,
    pub n: isize,
}

/// Suggested 90° turn for an imported PDF whose pages lie cross-grain against the sheet cell.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SourceTurnSuggestion {
    pub scale: f64,
    pub turned_scale: f64,
}

/// Lightweight engine-computed imposition metrics embedded in `VolumeSettingsView` and
/// `ImpositionPreviewResult` so UI controls never duplicate Rust geometry or bindery math.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionSummary {
    pub pages_per_sheet: usize,
    pub spine_fold_layers: usize,
    pub max_sewing_stations: usize,
    pub back_needs_180: bool,
    pub centerfold_is_back: bool,
    pub vertical_fold_fracs: Vec<f64>,
    pub horizontal_fold_fracs: Vec<f64>,
    /// True when placed pages leave less than `trim_min_margin_mm` to the sheet edge, so corner
    /// trim marks would be omitted if `trim_marks` is enabled.
    pub trim_suppressed: bool,
    pub trim_clearance_mm: f64,
    pub trim_min_margin_mm: f64,
    pub suggested_creep_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_turn_suggestion: Option<SourceTurnSuggestion>,
}

/// Stateless query describing which sheet side and book context to preview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct ImpositionPreviewQuery {
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub is_back: bool,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub sheet_in_sig: usize,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub sig_index: usize,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 100_000)))]
    pub logical_pages: Option<usize>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 5000.0)))]
    pub source_page_w_mm: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 5000.0)))]
    pub source_page_h_mm: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub upright_source: bool,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.01, max = 2.0)))]
    pub caliper_mm: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_registration_front: bool,
}

/// Single-source-of-truth imposition preview payload returned by Rust to the Studio UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionPreviewResult {
    pub sheet: SheetGeometry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub registration_front: Option<SheetGeometry>,
    pub plan: SignaturePlan,
    pub feed_order: Vec<FeedToken>,
    pub summary: ImpositionSummary,
}

/// Suggested creep (mm) to align fore-edges of the largest signature: the innermost bifolium
/// wraps `max_sheets_in_sig * spine_fold_layers - 1` outer layers of paper, pushing out by
/// roughly one leaf caliper per wrapped layer.
pub fn suggested_creep_mm(
    caliper_mm: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let total_bifolia = max_sheets_in_sig * format.spine_fold_layers();
    if total_bifolia <= 1 || !caliper_mm.is_finite() || caliper_mm <= 0.0 {
        return 0.0;
    }
    let raw = caliper_mm * (total_bifolia - 1) as f64;
    ((raw * 20.0).round() / 20.0).min(15.0)
}

/// Summarizes the printer feed sequence for `total_sheets` physical sheets under `spec.duplex_mode`.
/// Always runs in O(1) time and memory regardless of `total_sheets`.
pub fn compute_feed_order(spec: &ImpositionSpec, total_sheets: usize) -> Vec<FeedToken> {
    let total = total_sheets.max(1);
    let reverse = spec.reverse_manual_backs;
    let run = |kind: FeedTokenKind, descending: bool| -> Vec<FeedToken> {
        if total <= 4 {
            return if descending {
                (1..=total)
                    .rev()
                    .map(|n| FeedToken {
                        kind,
                        n: n as isize,
                    })
                    .collect()
            } else {
                (1..=total)
                    .map(|n| FeedToken {
                        kind,
                        n: n as isize,
                    })
                    .collect()
            };
        }
        let (first, second, last) = if descending {
            (total as isize, (total - 1) as isize, 1isize)
        } else {
            (1isize, 2isize, total as isize)
        };
        vec![
            FeedToken { kind, n: first },
            FeedToken { kind, n: second },
            FeedToken {
                kind: FeedTokenKind::Gap,
                n: 0,
            },
            FeedToken { kind, n: last },
        ]
    };
    match spec.duplex_mode {
        DuplexMode::FrontsOnly => run(FeedTokenKind::Front, false),
        DuplexMode::BacksOnly => run(FeedTokenKind::Back, reverse),
        DuplexMode::ManualDuplex => {
            let mut out = run(FeedTokenKind::Front, false);
            out.push(FeedToken {
                kind: FeedTokenKind::Gap,
                n: -1,
            });
            out.extend(run(FeedTokenKind::Back, reverse));
            out
        }
        DuplexMode::Duplex => {
            let mut out = Vec::new();
            for i in 1..=total.min(3) as isize {
                out.push(FeedToken {
                    kind: FeedTokenKind::Front,
                    n: i,
                });
                out.push(FeedToken {
                    kind: FeedTokenKind::Back,
                    n: i,
                });
            }
            if total > 3 {
                out.push(FeedToken {
                    kind: FeedTokenKind::Gap,
                    n: 0,
                });
            }
            out
        }
    }
}

/// Computes `ImpositionSummary` for a volume or preview without generating a full PDF.
pub fn compute_imposition_summary(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    caliper_mm: f64,
    max_sheets_in_sig: usize,
) -> ImpositionSummary {
    let layout = spec.format.layout();
    let (avail_w, avail_h) = spec.cell_available_mm();
    let (src_w, src_h) = match source_page_mm {
        Some((w, h)) => {
            if upright_source {
                (w, h)
            } else {
                spec.placed_source_dims(w, h)
            }
        }
        None => (avail_w, avail_h),
    };
    let scale = compute_placement_scale(
        src_w * MM_TO_PT,
        src_h * MM_TO_PT,
        avail_w * MM_TO_PT,
        avail_h * MM_TO_PT,
        spec.scaling_mode,
    );
    let placed_w = src_w * scale;
    let placed_h = src_h * scale;
    let (_, _, _, _, trim_room, trim_clearance_mm) =
        compute_trim_bounds_mm(spec, placed_w, placed_h);

    // Suggest a 90° source rotation for imported PDFs whose pages lie cross-grain against the cell.
    let source_turn_suggestion = if !upright_source && spec.source_rotation == SourceRotation::None
    {
        source_page_mm.and_then(|(pw, ph)| {
            let turned_scale = compute_placement_scale(
                ph * MM_TO_PT,
                pw * MM_TO_PT,
                avail_w * MM_TO_PT,
                avail_h * MM_TO_PT,
                spec.scaling_mode,
            );
            let page_landscape = pw > ph;
            let cell_landscape = avail_w > avail_h;
            if page_landscape != cell_landscape && scale < 0.999 && turned_scale > scale + 0.005 {
                Some(SourceTurnSuggestion {
                    scale,
                    turned_scale,
                })
            } else {
                None
            }
        })
    } else {
        None
    };

    ImpositionSummary {
        pages_per_sheet: layout.pages_per_sheet,
        spine_fold_layers: layout.spine_fold_layers,
        max_sewing_stations: MAX_SEWING_STATIONS,
        back_needs_180: spec.back_needs_180_rotation(),
        centerfold_is_back: layout.centerfold_is_back,
        vertical_fold_fracs: layout.vertical_fold_fracs.to_vec(),
        horizontal_fold_fracs: layout.horizontal_fold_fracs.to_vec(),
        trim_suppressed: !trim_room,
        trim_clearance_mm,
        trim_min_margin_mm: TRIM_MIN_MARGIN_MM,
        suggested_creep_mm: suggested_creep_mm(caliper_mm, max_sheets_in_sig, spec.format),
        source_turn_suggestion,
    }
}

/// Computes `(left_x, right_x, bot_y, top_y, has_trim_room, min_clearance_mm)` from placed page
/// dimensions (mm) using `FoldLayout`. Shared identically by `compute_imposition_summary` and
/// `compute_sheet_marks_mm`.
pub(super) fn compute_trim_bounds_mm(
    spec: &ImpositionSpec,
    placed_w_mm: f64,
    placed_h_mm: f64,
) -> (f64, f64, f64, f64, bool, f64) {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let rows = layout.rows;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (avail_w, avail_h) = spec.cell_available_mm();

    let (left_x, right_x) = match spec.page_positioning {
        PagePositioning::SpineAligned => {
            let left_fold = sheet_w * layout.spine_fold_fracs[0];
            let right_fold = sheet_w * layout.spine_fold_fracs[layout.spine_fold_fracs.len() - 1];
            (
                (left_fold - placed_w_mm).max(0.0),
                (right_fold + placed_w_mm).min(sheet_w),
            )
        }
        PagePositioning::Centered => {
            let pad = (avail_w - placed_w_mm) * 0.5;
            (
                (margin + pad).max(0.0),
                (sheet_w - margin - pad).min(sheet_w),
            )
        }
    };
    let (bot_y, _) = placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin, placed_h_mm);
    let (_, top_y) =
        placed_row_vertical_span(spec, rows - 1, rows, cell_h, avail_h, margin, placed_h_mm);
    let clearance = left_x.min(bot_y).max(0.0);
    let trim_room = left_x >= TRIM_MIN_MARGIN_MM && bot_y >= TRIM_MIN_MARGIN_MM;
    (left_x, right_x, bot_y, top_y, trim_room, clearance)
}

/// Computes all vector print-mark primitives in sheet millimetres (PDF bottom-left origin).
/// Shared as the single source of truth between PDF rendering (`draw_print_marks`) and Studio preview.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_sheet_marks_mm(
    spec: &ImpositionSpec,
    is_back: bool,
    sig_index: usize,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    num_sigs: usize,
    placed_w_mm: f64,
    placed_h_mm: f64,
) -> (SheetMarksGeometry, bool, f64) {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let rows = layout.rows;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (_avail_w, avail_h) = spec.cell_available_mm();
    let primary_fold_x = primary_spine_fold_x(spec, sheet_w);

    let line = |x1: f64, y1: f64, x2: f64, y2: f64, width_pt: f64, styled: bool| MarkLine {
        x1,
        y1,
        x2,
        y2,
        width_pt,
        styled,
    };

    let mut marks = SheetMarksGeometry::default();

    if spec.fold_marks {
        let inset = 5.5;
        let len = 5.0;
        for &frac in layout.vertical_fold_fracs {
            let fx = sheet_w * frac;
            marks
                .fold
                .push(line(fx, inset, fx, inset + len, 0.25, true));
            marks.fold.push(line(
                fx,
                sheet_h - inset - len,
                fx,
                sheet_h - inset,
                0.25,
                true,
            ));
        }
        for &hfrac in layout.horizontal_fold_fracs {
            let fy = sheet_h * hfrac;
            marks
                .fold
                .push(line(inset, fy, inset + len, fy, 0.25, true));
            marks.fold.push(line(
                sheet_w - inset - len,
                fy,
                sheet_w - inset,
                fy,
                0.25,
                true,
            ));
            let cross = 2.5;
            for &vfrac in layout.vertical_fold_fracs {
                let fx = sheet_w * vfrac;
                marks
                    .fold
                    .push(line(fx - cross, fy, fx + cross, fy, 0.25, true));
                marks
                    .fold
                    .push(line(fx, fy - cross, fx, fy + cross, 0.25, true));
            }
        }
    }

    let (left_x, right_x, bot_y, top_y, trim_room, trim_clearance_mm) =
        compute_trim_bounds_mm(spec, placed_w_mm, placed_h_mm);

    if spec.trim_marks && trim_room {
        let gap = 1.5;
        let len = 3.5;
        let mut draw_corner = |cx: f64, cy: f64, sx: f64, sy: f64| {
            let hx0 = (cx + sx * gap).clamp(0.0, sheet_w);
            let hx1 = (cx + sx * (gap + len)).clamp(0.0, sheet_w);
            let vy0 = (cy + sy * gap).clamp(0.0, sheet_h);
            let vy1 = (cy + sy * (gap + len)).clamp(0.0, sheet_h);
            marks.trim.push(line(hx0, cy, hx1, cy, 0.25, true));
            marks.trim.push(line(cx, vy0, cx, vy1, 0.25, true));
        };
        draw_corner(left_x, bot_y, -1.0, -1.0);
        draw_corner(right_x, bot_y, 1.0, -1.0);
        draw_corner(left_x, top_y, -1.0, 1.0);
        draw_corner(right_x, top_y, 1.0, 1.0);
    }

    let outer_front = !is_back && sheet_in_sig == 0;
    let (seg_bot, seg_top) =
        placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin, placed_h_mm);

    if spec.spine_bounds_marks && outer_front {
        let half_tick = 2.2;
        let dead_zone = 4.5;
        if seg_bot >= dead_zone && seg_bot <= sheet_h - dead_zone {
            marks.spine_bounds.push(line(
                primary_fold_x - half_tick,
                seg_bot,
                primary_fold_x + half_tick,
                seg_bot,
                0.4,
                true,
            ));
        }
        if seg_top >= dead_zone && seg_top <= sheet_h - dead_zone {
            let hits_hfold = spec.fold_marks
                && layout
                    .horizontal_fold_fracs
                    .iter()
                    .any(|&hf| (seg_top - sheet_h * hf).abs() * MM_TO_PT < 1.0);
            if hits_hfold {
                let inner_gap = 3.2;
                let outer_end = 5.4;
                marks.spine_bounds.push(line(
                    primary_fold_x - outer_end,
                    seg_top,
                    primary_fold_x - inner_gap,
                    seg_top,
                    0.4,
                    true,
                ));
                marks.spine_bounds.push(line(
                    primary_fold_x + inner_gap,
                    seg_top,
                    primary_fold_x + outer_end,
                    seg_top,
                    0.4,
                    true,
                ));
            } else {
                marks.spine_bounds.push(line(
                    primary_fold_x - half_tick,
                    seg_top,
                    primary_fold_x + half_tick,
                    seg_top,
                    0.4,
                    true,
                ));
            }
        }
    }

    if spec.collation_marks && outer_front {
        let seg_h = (seg_top - seg_bot).max(12.0);
        let mark_w = 1.4;
        let pad = 22.0f64.min(seg_h * 0.16);
        let total_span = (seg_h - 2.0 * pad).max(8.0);
        let raw_step = if num_sigs > 1 {
            (total_span / num_sigs as f64).min(6.0)
        } else {
            6.0
        };
        let mark_h = 4.0f64.min((raw_step * 0.72).max(1.0));
        let usable = (total_span - mark_h).max(mark_h);
        let step = if num_sigs > 1 {
            (usable / (num_sigs - 1) as f64).min(6.0)
        } else {
            0.0
        };
        let y_top = seg_top - pad - (sig_index as f64) * step;
        let y_bot = (y_top - mark_h).max(seg_bot + pad);
        marks.collation.push(MarkBox {
            x: primary_fold_x - mark_w * 0.5,
            y: y_bot,
            w: mark_w,
            h: y_top - y_bot,
        });
    }

    if spec.sewing_marks.mode != SewingMarksMode::None {
        let is_innermost = sheet_in_sig + 1 == sheets_in_sig;
        let mut segments: Vec<(f64, f64, f64)> = Vec::new();
        match spec.sewing_marks.mode {
            SewingMarksMode::None => {}
            SewingMarksMode::SpineOutside => {
                if outer_front {
                    segments.push((primary_fold_x, seg_bot, seg_top));
                }
            }
            SewingMarksMode::SignatureCenter => {
                if is_back == layout.centerfold_is_back && is_innermost {
                    let (b, t) = placed_row_vertical_span(
                        spec,
                        layout.centerfold_row,
                        rows,
                        cell_h,
                        avail_h,
                        margin,
                        placed_h_mm,
                    );
                    segments.push((primary_fold_x, b, t));
                }
            }
            SewingMarksMode::AllFolios => {
                if !is_back {
                    for r in 0..rows {
                        let (b, t) = placed_row_vertical_span(
                            spec,
                            r,
                            rows,
                            cell_h,
                            avail_h,
                            margin,
                            placed_h_mm,
                        );
                        for &frac in layout.spine_fold_fracs {
                            segments.push((sheet_w * frac, b, t));
                        }
                    }
                }
            }
        }

        let stations = spec.sewing_marks.stations.clamp(2, MAX_SEWING_STATIONS);
        let pt_in_mm = 1.0 / MM_TO_PT;
        for (fx, sbot, stop) in segments {
            let seg_h = stop - sbot;
            if seg_h < 8.0 {
                continue;
            }
            let end_inset = spec.sewing_marks.margin_mm.min(seg_h * 0.35);
            let span = (seg_h - 2.0 * end_inset).max(pt_in_mm);
            let step = span / (stations - 1) as f64;
            let half_tape = (spec.sewing_marks.tape_width_mm * 0.5).min(step * 0.40);

            let mut ys = Vec::with_capacity(stations * 2);
            for i in 0..stations {
                let cy = sbot + end_inset + step * i as f64;
                let is_kettle = i == 0 || i + 1 == stations;
                if !is_kettle && half_tape > 0.4 * pt_in_mm {
                    ys.push(cy - half_tape);
                    ys.push(cy + half_tape);
                } else {
                    ys.push(cy);
                }
            }

            for y in ys {
                match spec.sewing_marks.style {
                    SewingMarkStyle::Crosshair => {
                        marks
                            .sewing_lines
                            .push(line(fx - 1.4, y, fx + 1.4, y, 0.35, false));
                        marks.sewing_dots.push(MarkBox {
                            x: fx - 0.42,
                            y: y - 0.42,
                            w: 0.84,
                            h: 0.84,
                        });
                    }
                    SewingMarkStyle::Tick => {
                        marks
                            .sewing_lines
                            .push(line(fx - 1.15, y, fx + 1.15, y, 0.3, false));
                    }
                    SewingMarkStyle::MicroDot => {
                        marks.sewing_dots.push(MarkBox {
                            x: fx - 0.28,
                            y: y - 0.28,
                            w: 0.56,
                            h: 0.56,
                        });
                    }
                }
            }
        }
    }

    (marks, trim_room, trim_clearance_mm)
}

/// Computes the exact `SheetGeometry` for a single sheet side in millimetres.
#[allow(clippy::too_many_arguments)]
pub fn compute_sheet_geometry(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    max_sheets_in_sig: usize,
    sig_index: usize,
    num_sigs: usize,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    source_page_of: Option<&dyn Fn(usize) -> Option<usize>>,
) -> SheetGeometry {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let cols = layout.cols;
    let rows = layout.rows;
    let cell_w = sheet_w / cols as f64;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (avail_w, avail_h) = spec.cell_available_mm();

    let effective_rotation = if upright_source {
        SourceRotation::None
    } else {
        spec.source_rotation
    };
    let (src_w, src_h) = match source_page_mm {
        Some((w, h)) => {
            if effective_rotation == SourceRotation::None {
                (w, h)
            } else {
                (h, w)
            }
        }
        None => (avail_w, avail_h),
    };
    let scale = compute_placement_scale(
        src_w * MM_TO_PT,
        src_h * MM_TO_PT,
        avail_w * MM_TO_PT,
        avail_h * MM_TO_PT,
        spec.scaling_mode,
    );
    let placed_w = src_w * scale;
    let placed_h = src_h * scale;

    let sheets_in_sig = sheets_in_sig.max(1);
    let sheet_in_sig = sheet_in_sig.min(sheets_in_sig - 1);
    let max_sheets_in_sig = max_sheets_in_sig.max(sheets_in_sig);

    let sig_pages = sheets_in_sig * layout.pages_per_sheet;
    let side_cells = build_side_cells_from_layout(
        layout,
        spec.page_direction,
        sig_pages,
        sheet_in_sig,
        is_back,
        Some,
    );

    let cells = side_cells
        .into_iter()
        .map(|c| {
            let sig_page_1based = c.page.unwrap_or(0) + 1;
            let creep = cell_creep(
                spec.creep_mm,
                sheet_in_sig,
                c.leaf_depth,
                max_sheets_in_sig,
                spec.format,
            );
            let (px0, py0) = cell_origin(
                spec, c.col, c.row, rows, cell_w, cell_h, avail_w, avail_h, margin, placed_w,
                placed_h, creep,
            );
            let clip_x0 = c.col as f64 * cell_w;
            let clip_y0 = c.row as f64 * cell_h;
            let x0 = px0.max(clip_x0);
            let y0 = py0.max(clip_y0);
            let x1 = (px0 + placed_w).min(clip_x0 + cell_w);
            let y1 = (py0 + placed_h).min(clip_y0 + cell_h);
            let src_page = source_page_of
                .and_then(|f| f(sig_page_1based))
                .unwrap_or(sig_page_1based);
            PlacedCellGeometry {
                col: c.col,
                row: c.row,
                rotate_180: c.rotate_180,
                quarter_turn: effective_rotation.quarter_turns_for_page(src_page),
                label: sig_page_1based,
                x: x0,
                y: y0,
                w: (x1 - x0).max(0.0),
                h: (y1 - y0).max(0.0),
            }
        })
        .collect();

    let (marks, _, _) = compute_sheet_marks_mm(
        spec,
        is_back,
        sig_index,
        sheet_in_sig,
        sheets_in_sig,
        num_sigs.max(1),
        placed_w,
        placed_h,
    );

    let vertical_folds: Vec<f64> = layout
        .vertical_fold_fracs
        .iter()
        .map(|&f| sheet_w * f)
        .collect();
    let horizontal_folds: Vec<f64> = layout
        .horizontal_fold_fracs
        .iter()
        .map(|&f| sheet_h * f)
        .collect();

    SheetGeometry {
        sheet_w,
        sheet_h,
        cols,
        rows,
        margin,
        cells,
        rotate_180: is_back && spec.back_needs_180_rotation(),
        off_x: if is_back { spec.back_offset_x_mm } else { 0.0 },
        off_y: if is_back { spec.back_offset_y_mm } else { 0.0 },
        vertical_folds,
        horizontal_folds,
        marks,
    }
}

/// Computes the complete, single-source-of-truth imposition preview payload for the Studio UI.
/// Validates `spec` and bounds `query` so malformed or extreme inputs fail cleanly without
/// panicking or exhausting memory.
pub fn preview_imposition(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
) -> Result<ImpositionPreviewResult, String> {
    spec.validate()?;

    if let Some(total) = query.logical_pages
        && total > MAX_PREVIEW_LOGICAL_PAGES
    {
        return Err(format!(
            "logical_pages exceeds preview limit of {MAX_PREVIEW_LOGICAL_PAGES} (got {total})"
        ));
    }
    if let Some(w) = query.source_page_w_mm
        && (!w.is_finite() || !(1.0..=5000.0).contains(&w))
    {
        return Err(format!(
            "source_page_w_mm must be between 1 and 5000 mm (got {})",
            crate::model::format_f64_compact(w)
        ));
    }
    if let Some(h) = query.source_page_h_mm
        && (!h.is_finite() || !(1.0..=5000.0).contains(&h))
    {
        return Err(format!(
            "source_page_h_mm must be between 1 and 5000 mm (got {})",
            crate::model::format_f64_compact(h)
        ));
    }
    if let Some(c) = query.caliper_mm
        && (!c.is_finite() || !(0.01..=2.0).contains(&c))
    {
        return Err(format!(
            "caliper_mm must be between 0.01 and 2 mm (got {})",
            crate::model::format_f64_compact(c)
        ));
    }

    let source_page_mm = match (query.source_page_w_mm, query.source_page_h_mm) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };

    let raw_pages = query.logical_pages;
    let selected_pages = match (spec.page_range.as_deref(), raw_pages) {
        (Some(raw), Some(total)) if !raw.trim().is_empty() && total > 0 => {
            parse_page_range(raw, total).ok()
        }
        _ => None,
    };

    let plan = match raw_pages {
        Some(total) if total > 0 => plan_signatures_for_document(total, spec),
        _ => {
            let fallback_sheets = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
            let pps = spec.format.pages_per_sheet();
            SignaturePlan {
                logical_pages: 0,
                padded_pages: fallback_sheets * pps,
                blank_pages: fallback_sheets * pps,
                pages_per_sheet: pps,
                front_flyleaf_pages: spec.front_flyleaves.min(MAX_FLYLEAVES) * 2,
                back_flyleaf_pages: spec.back_flyleaves.min(MAX_FLYLEAVES) * 2,
                leading_blank_pages: 0,
                trailing_blank_pages: fallback_sheets * pps,
                total_sheets: fallback_sheets,
                sheets_per_sig: vec![fallback_sheets],
            }
        }
    };

    let num_sigs = plan.sheets_per_sig.len().max(1);
    let sig_index = query.sig_index.min(num_sigs - 1);
    let sheets_in_sig = plan
        .sheets_per_sig
        .get(sig_index)
        .copied()
        .unwrap_or(1)
        .max(1);
    let max_sheets_in_sig = plan
        .sheets_per_sig
        .iter()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);
    let sheet_in_sig = query.sheet_in_sig.min(sheets_in_sig - 1);

    let sig_page_offset: usize = plan.sheets_per_sig[..sig_index]
        .iter()
        .map(|&k| k * plan.pages_per_sheet)
        .sum();
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;

    let resolve_source_page = |sig_page_1based: usize| -> Option<usize> {
        let global = sig_page_offset + sig_page_1based.saturating_sub(1);
        if global < content_start || global >= content_end {
            return None;
        }
        let logical_idx = global - content_start;
        if let Some(ref sel) = selected_pages {
            sel.get(logical_idx).map(|&idx| idx + 1)
        } else {
            Some(logical_idx + 1)
        }
    };

    let source_fn: Option<&dyn Fn(usize) -> Option<usize>> = raw_pages
        .filter(|&p| p > 0)
        .map(|_| &resolve_source_page as _);

    let sheet = compute_sheet_geometry(
        spec,
        query.is_back,
        sheet_in_sig,
        sheets_in_sig,
        max_sheets_in_sig,
        sig_index,
        num_sigs,
        source_page_mm,
        query.upright_source,
        source_fn,
    );

    let registration_front = if query.include_registration_front {
        Some(compute_sheet_geometry(
            spec,
            false,
            0,
            1,
            max_sheets_in_sig,
            0,
            1,
            source_page_mm,
            query.upright_source,
            None,
        ))
    } else {
        None
    };

    let caliper = query.caliper_mm.unwrap_or(DEFAULT_PAPER_CALIPER_MM);
    let summary = compute_imposition_summary(
        spec,
        source_page_mm,
        query.upright_source,
        caliper,
        max_sheets_in_sig,
    );
    let feed_order = compute_feed_order(spec, plan.total_sheets);

    Ok(ImpositionPreviewResult {
        sheet,
        registration_front,
        plan,
        feed_order,
        summary,
    })
}
