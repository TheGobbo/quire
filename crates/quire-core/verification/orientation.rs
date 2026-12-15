//! Orientation of source pages and sheet sides before the physical folds.
use crate::duplex::sides::SheetCell;
use crate::fold::cells::FoldCellTemplate;
use crate::packing::{
    model::{FlipEdge, SourceRotation},
    signatures::displays,
};
use crate::physical::{self, Face};
use crate::signature::{SignaturePlan, indexed, resolves};
use vstd::prelude::*;

verus! {
    pub open spec fn source_turn(rotation: SourceRotation, page: int) -> int {
        let alternating = if page % 2 == 0 { -1int } else { 1 };
        match rotation {
            SourceRotation::None => 0,
            SourceRotation::Cw90 => 1,
            SourceRotation::Ccw90 => -1,
            SourceRotation::OddCwEvenCcw => alternating,
            SourceRotation::OddCcwEvenCw => -alternating,
        }
    }

    pub(crate) open spec fn side_turn(edge: FlipEdge, portrait: bool, back: bool) -> bool {
        back && ((edge is LongEdge) != portrait)
    }

    // First rotate the PDF side in its own frame. Turning over the sheet
    // about its chosen edge then reflects one coordinate and one text axis.
    pub(crate) closed spec fn folded(
        c: SheetCell, cols: usize, rows: usize, back: bool, rtl: bool, edge: FlipEdge, portrait: bool,
    ) -> Face {
        let turn = side_turn(edge, portrait, back);
        let x = if turn { cols - 1 - c.col } else { c.col as int };
        let y = if turn { rows - 1 - c.row } else { c.row as int };
        let down = c.rotate_180 != turn;
        let vertical = if portrait { edge is LongEdge } else { edge is ShortEdge };
        let flip_x = back && vertical;
        let flip_y = back && !vertical;
        let printed = Face {
            x: if flip_x { cols - 1 - x } else { x },
            y: if flip_y { rows - 1 - y } else { y },
            rank: if back { 1 } else { 0 },
            left: down != flip_x, down: down != flip_y, back,
        };
        physical::fold(printed, cols as int, rows as int, 2, rtl)
    }

    pub(crate) proof fn compensated(
        c: SheetCell, t: FoldCellTemplate, cols: usize, rows: usize, back: bool, rtl: bool,
    )
        requires
            c.row == t.row, c.rotate_180 == t.rotate_180,
            if rtl { c.col + t.col + 1 == cols } else { c.col == t.col },
        ensures forall|edge: FlipEdge, portrait: bool|
            #[trigger] folded(c, cols, rows, back, rtl, edge, portrait) ==
                physical::physical_face(t, cols as int, rows as int, back, rtl),
    {}

    pub(crate) open spec fn can_place(plan: SignaturePlan, cell: SheetCell) -> bool {
        &&& indexed(plan)
        &&& if let Some(k) = cell.page {
            &&& k < plan.logical_pages
            &&& forall|source: usize| #[trigger] resolves(plan, k, source) ==> source < usize::MAX
        } else { true }
    }

    pub(crate) open spec fn placement(
        plan: SignaturePlan, rotation: SourceRotation, cell: SheetCell, result: Option<(usize, usize, i8)>,
    ) -> bool {
        match result {
            None => cell.page.is_none(),
            Some((k, source, turns)) => {
                let head = if cell.rotate_180 { 2int } else { 0 };
                &&& cell.page == Some(k) && resolves(plan, k, source)
                &&& -1 <= turns <= 2
                &&& (turns - head) % 4 == source_turn(rotation, source + 1) % 4
                &&& (turns % 2 == 1) == !(rotation is None)
            }
        }
    }

    // The turn that survives the folds must match the preview's source page.
    pub(crate) open spec fn matches_preview(
        plan: SignaturePlan, total: usize, base: usize, local: usize, c: SheetCell,
    ) -> bool {
        &&& can_place(plan, c)
        &&& forall|rotation: SourceRotation, result: Option<(usize, usize, i8)>, shown: Option<usize>|
            #[trigger] placement(plan, rotation, c, result)
            && #[trigger] displays(plan, base, (local + 1) as usize, shown)
            ==> match result {
                None => shown.is_none(),
                Some((_, source, turns)) => {
                    &&& source < total && shown == Some((source + 1) as usize)
                    &&& (turns - if c.rotate_180 { 2int } else { 0 }) % 4 ==
                        source_turn(rotation, shown.unwrap() as int) % 4
                }
            }
    }
}
