//! Track a face through the physical folds, then nest the folded sheets.
//! The geometric model uses grid coordinates and axis directions only.
//! Compare its result to the assigned half and offset after folding.
use crate::fold::cells::{self, FoldCellTemplate};
use vstd::prelude::*;

verus! {
    // Coordinates start at the lower left on the front. Rank zero faces the reader.
    // Half turns can only change the signs of the text's right, up and normal axes.
    pub struct Face {
        pub x: int,
        pub y: int,
        pub rank: int,
        pub left: bool,
        pub down: bool,
        pub back: bool,
    }

    // Fold the longer dimension in half. A square folds top behind bottom.
    // The moving half turns over and its stack reverses behind the fixed one.
    pub open spec fn fold(f: Face, cols: int, rows: int, height: int, rtl: bool) -> Face
        decreases cols + rows,
    {
        if cols <= 0 || rows <= 0 || (cols == 1 && rows == 1) {
            f
        } else {
            let vertical = cols > rows;
            let moving = if vertical {
                if rtl { f.x >= cols / 2 } else { f.x < cols / 2 }
            } else {
                f.y >= rows / 2
            };
            let turn_x = moving && !vertical;
            let turn_y = moving && vertical;
            let origin = if vertical && !rtl { cols / 2 } else { 0 };
            let face = Face {
                x: (if turn_y { cols - 1 - f.x } else { f.x }) - origin,
                y: if turn_x { rows - 1 - f.y } else { f.y },
                rank: if moving { 2 * height - 1 - f.rank } else { f.rank },
                left: f.left != turn_y,
                down: f.down != turn_x,
                back: f.back != moving,
            };
            let w = if vertical { cols / 2 } else { cols };
            let h = if vertical { rows } else { rows / 2 };
            fold(face, w, h, 2 * height, rtl)
        }
    }

    // The planner mirrors columns for RTL. Viewing the back through the
    // front reverses its x coordinate and right axis after a book turn.
    pub open spec fn physical_face(
        t: FoldCellTemplate, cols: int, rows: int, back: bool, rtl: bool,
    ) -> Face {
        let col = if rtl { cols - 1 - t.col } else { t.col as int };
        let face = Face {
            x: if back { cols - 1 - col } else { col },
            y: t.row as int, rank: if back { 1 } else { 0 },
            left: back != t.rotate_180, down: t.rotate_180, back,
        };
        fold(face, cols, rows, 2, rtl)
    }

    pub open spec fn upright_slot(
        t: FoldCellTemplate, cols: int, rows: int, index: int, rtl: bool,
    ) -> bool {
        let w = cols * rows;
        let face = physical_face(t, cols, rows, index >= w, rtl);
        &&& face.x == 0 && face.y == 0
        &&& !face.down && face.left == face.back
        &&& face.back == (face.rank % 2 == 1)
        &&& face.rank == (if t.half is Front { 0 } else { w }) + t.offset
    }

    // Evaluate both directions over the front and back arrays in all_formats.
    pub open spec fn upright_prefix(cs: Seq<FoldCellTemplate>, cols: int, rows: int, n: int) -> bool
        decreases n,
    {
        n <= 0 || (
            upright_slot(cs[n - 1], cols, rows, n - 1, false)
            && upright_slot(cs[n - 1], cols, rows, n - 1, true)
            && upright_prefix(cs, cols, rows, n - 1)
        )
    }

    pub open spec fn folds_upright(cs: Seq<FoldCellTemplate>, cols: int, rows: int) -> bool {
        &&& cols > 0 && rows > 0 && (cols * rows) % 2 == 0
        &&& upright_prefix(cs, cols, rows, cs.len() as int)
    }

    proof fn physical_cell(cs: Seq<FoldCellTemplate>, cols: int, rows: int, n: int, i: int, rtl: bool)
        requires 0 <= i < n <= cs.len(), upright_prefix(cs, cols, rows, n),
        ensures upright_slot(cs[i], cols, rows, i, rtl),
        decreases n,
    {
        if i + 1 < n {
            physical_cell(cs, cols, rows, n - 1, i, rtl);
        }
    }

    // Nesting places the front blocks outermost first, then the back blocks
    // innermost first. Each block keeps the order it had on the folded sheet.
    pub open spec fn reads_upright(
        cs: Seq<FoldCellTemplate>, cols: int, rows: int, cell: int, rtl: bool,
        sheets: usize, sheet: usize, page: usize,
    ) -> bool {
        let w = cols * rows;
        let f = physical_face(cs[cell], cols, rows, cell >= w, rtl);
        reads_at(f, w, sheets, sheet, page)
    }

    pub open spec fn reads_at(f: Face, w: int, sheets: usize, sheet: usize, page: usize) -> bool {
        let block = if f.rank < w { sheet as int } else { 2 * sheets - 1 - sheet };
        let within = if f.rank < w { f.rank } else { f.rank - w };
        &&& f.x == 0 && f.y == 0
        &&& !f.down && f.left == f.back && f.back == (page % 2 == 1)
        &&& page == block * w + within
    }

    pub proof fn nested_position(
        cs: Seq<FoldCellTemplate>, cols: int, rows: int, cell: int, rtl: bool,
        n: usize, pps: usize, sheets: usize, sheet: usize, page: usize,
    )
        requires
            folds_upright(cs, cols, rows), 0 <= cell < cs.len(), sheet < sheets,
            pps == 2 * (cols * rows), n == sheets * (pps as int / 2) * 2,
            cells::valid_address(cs[cell], n, pps, sheet),
            cells::is_page(cs[cell], n, pps, sheet, page),
        ensures reads_upright(cs, cols, rows, cell, rtl, sheets, sheet, page),
    {
        physical_cell(cs, cols, rows, cs.len() as int, cell, rtl);
        let w = cols * rows;
        let f = physical_face(cs[cell], cols, rows, cell >= w, rtl);
        assert((2 * sheets - 1 - sheet) * w == n - w - sheet * w) by (nonlinear_arith)
            requires n == sheets * w * 2;
        assert(page % 2 == f.rank % 2) by (nonlinear_arith)
            requires w % 2 == 0, page == sheet * w + f.rank
                || page == (2 * sheets - 1 - sheet) * w + f.rank - w;
    }
}
