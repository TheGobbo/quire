//! Physical page rectangles shared by the PDF writer, preview and print checks.
//! Work in the upright side's millimetres until the final PDF transform.

use super::ImpositionSpec;
use super::fold::{SheetCell, cell_creep};
use super::geometry::{SourceFit, cell_origin, effective_creep_mm};

pub(super) struct PlacementGrid<'a> {
    pub(super) spec: &'a ImpositionSpec,
    max_sheets: usize,
    pub(super) total_creep: f64,
    pub cell_w: f64,
    pub cell_h: f64,
}

/// The uncut page and the portion still visible inside its own cell.
/// A side's offset (`ImpositionSpec::side_offset_mm`) moves both rectangles
/// together, on the front and on the back.
pub(super) struct PlacedPage {
    pub fit: SourceFit,
    pub page_x: f64,
    pub page_y: f64,
    pub page_w: f64,
    pub page_h: f64,
    pub creep_dx: f64,
    pub clip_x: f64,
    pub clip_y: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl<'a> PlacementGrid<'a> {
    pub fn new(spec: &'a ImpositionSpec, caliper_mm: f64, max_sheets: usize) -> Self {
        let (cols, rows) = spec.format.grid_dims();
        Self {
            spec,
            max_sheets,
            total_creep: effective_creep_mm(spec, caliper_mm, max_sheets),
            cell_w: spec.sheet_width_mm / cols as f64,
            cell_h: spec.sheet_height_mm / rows as f64,
        }
    }

    pub fn place(
        &self,
        cell: &SheetCell,
        sheet_in_sig: usize,
        source_mm: Option<(f64, f64)>,
        upright: bool,
    ) -> PlacedPage {
        let spec = self.spec;
        let fit = SourceFit::new(spec, source_mm, upright);
        let (page_w, page_h) = fit.placed_mm();
        let creep = cell_creep(
            self.total_creep,
            sheet_in_sig,
            cell.leaf_depth,
            self.max_sheets,
            spec.format,
        );
        let (avail_w, avail_h) = spec.cell_available_mm();
        let (page_x, page_y) = cell_origin(
            spec,
            cell.col,
            cell.row,
            spec.format.layout().rows,
            self.cell_w,
            self.cell_h,
            avail_w,
            avail_h,
            spec.sheet_margin_mm,
            page_w,
            page_h,
            creep,
        );
        let clip_x = cell.col as f64 * self.cell_w;
        let clip_y = cell.row as f64 * self.cell_h;
        let x = page_x.max(clip_x);
        let y = page_y.max(clip_y);
        let w = ((page_x + page_w).min(clip_x + self.cell_w) - x).max(0.0);
        let h = ((page_y + page_h).min(clip_y + self.cell_h) - y).max(0.0);
        PlacedPage {
            fit,
            page_x,
            page_y,
            page_w,
            page_h,
            creep_dx: if cell.col.is_multiple_of(2) {
                creep
            } else {
                -creep
            },
            clip_x,
            clip_y,
            x,
            y,
            w,
            h,
        }
    }
}
