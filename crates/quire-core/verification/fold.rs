//! Page assignment on one complete, padded signature. Run with `make verify-imposition`.
//!
//! `n` counts pages, `pps` counts pages per sheet, `w = pps/2` is the number
//! of cells on one side. Page `p`, sheet `s` and table indices are zero-based.
//! `Front` and `Back` denote signature halves, independent of which side is printed.
//!
//! The included source defines both the executable arithmetic and all eight tables.
//! Its contracts refer to the predicates below only during verification.

use crate::duplex::sides::{SheetCell, SheetSide, order_sides_for_output};
use crate::packing::model::ImpositionSpec;
use crate::packing::signatures::{advance_signature, selected_page, signature_window};
use crate::signature::SignaturePlan;
use assembly::CellPages;
use cells::FoldCellTemplate;
use layout::FoldLayout;
use layout::binding::{ImpositionFormat, PageDirection};

#[vstd::prelude::verus_verify]
#[path = "layout.rs"]
pub(crate) mod layout;

#[vstd::prelude::verus_verify]
#[path = "assembly.rs"]
pub(crate) mod assembly;

#[vstd::prelude::verus_verify]
#[path = "pairing.rs"]
pub(crate) mod pairing;

#[vstd::prelude::verus_verify]
#[path = "output.rs"]
pub(crate) mod output;

#[vstd::prelude::verus_verify]
pub(crate) mod cells {
    use super::layout::binding::{ImpositionFormat, dimensions};
    use crate::physical::folds_upright;
    use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_bound};
    use vstd::arithmetic::mul::lemma_mul_inequality;
    use vstd::prelude::*;

    include!("../src/impose/fold/cells.rs");

    verus! {
        // A slot is the half of the signature and offset assigned to a cell.
        // Its position on the sheet and the direction of its text are separate.
        pub open spec fn contains_slot(cs: Seq<FoldCellTemplate>, h: SheetHalf, o: int) -> bool
            decreases cs.len()
        {
            cs.len() > 0 && ((cs[0].half == h && cs[0].offset == o)
                || contains_slot(cs.drop_first(), h, o))
        }

        pub open spec fn entries(cs: Seq<FoldCellTemplate>, w: int) -> bool {
            &&& cs.len() == 2 * w
            &&& forall|h: SheetHalf, o: int| 0 <= o < w ==> #[trigger] contains_slot(cs, h, o)
            &&& forall|i: int| 0 <= i < cs.len() ==> #[trigger] cs[i].offset < w
            &&& forall|i: int, j: int| 0 <= i < j < cs.len() ==>
                #[trigger] cs[i].half != #[trigger] cs[j].half || cs[i].offset != cs[j].offset
        }

        pub open spec fn row_order(cs: Seq<FoldCellTemplate>, cols: int) -> bool {
            forall|i: int| 0 <= i < cs.len() ==> {
                let t = #[trigger] cs[i];
                &&& t.col < cols
                &&& t.row * cols + t.col == i
                &&& t.row * cols + cols <= cs.len()
            }
        }

        pub open spec fn grid(cs: Seq<FoldCellTemplate>, cols: int, rows: int) -> bool {
            cs.len() == cols * rows && row_order(cs, cols)
        }

        pub(super) open spec fn tables(
            format: ImpositionFormat,
        ) -> (Seq<FoldCellTemplate>, Seq<FoldCellTemplate>) {
            match format {
                ImpositionFormat::Folio => (FOLIO_FRONT_LTR@, FOLIO_BACK_LTR@),
                ImpositionFormat::Quarto => (QUARTO_FRONT_LTR@, QUARTO_BACK_LTR@),
                ImpositionFormat::Octavo => (OCTAVO_FRONT_LTR@, OCTAVO_BACK_LTR@),
                ImpositionFormat::Sextodecimo => (SEXTODECIMO_FRONT_LTR@, SEXTODECIMO_BACK_LTR@),
            }
        }

        // The largest format has 32 cells. One more unfolding reaches the empty sequence.
        pub(super) proof fn all_formats(format: ImpositionFormat)
            ensures ({
                let (front, back) = tables(format);
                let (cols, rows) = dimensions(format);
                &&& grid(front, cols as int, rows as int)
                &&& grid(back, cols as int, rows as int)
                &&& entries(front + back, cols * rows)
                &&& folds_upright(front + back, cols as int, rows as int)
            }),
        {
            reveal_with_fuel(contains_slot, 33);
            assert(grid(FOLIO_FRONT_LTR@, 2, 1));
            assert(grid(FOLIO_BACK_LTR@, 2, 1));
            assert(entries(FOLIO_FRONT_LTR@ + FOLIO_BACK_LTR@, 2));
            assert(folds_upright(FOLIO_FRONT_LTR@ + FOLIO_BACK_LTR@, 2, 1)) by (compute_only);

            assert(grid(QUARTO_FRONT_LTR@, 2, 2));
            assert(grid(QUARTO_BACK_LTR@, 2, 2));
            assert(entries(QUARTO_FRONT_LTR@ + QUARTO_BACK_LTR@, 4));
            assert(folds_upright(QUARTO_FRONT_LTR@ + QUARTO_BACK_LTR@, 2, 2)) by (compute_only);

            assert(grid(OCTAVO_FRONT_LTR@, 4, 2));
            assert(grid(OCTAVO_BACK_LTR@, 4, 2));
            assert(entries(OCTAVO_FRONT_LTR@ + OCTAVO_BACK_LTR@, 8));
            assert(folds_upright(OCTAVO_FRONT_LTR@ + OCTAVO_BACK_LTR@, 4, 2)) by (compute_only);

            assert(grid(SEXTODECIMO_FRONT_LTR@, 4, 4));
            assert(grid(SEXTODECIMO_BACK_LTR@, 4, 4));
            assert(entries(SEXTODECIMO_FRONT_LTR@ + SEXTODECIMO_BACK_LTR@, 16));
            assert(folds_upright(SEXTODECIMO_FRONT_LTR@ + SEXTODECIMO_BACK_LTR@, 4, 4)) by (compute_only);
        }

        // Read from the nearest end of the signature. Opposite halves count
        // in opposite directions, and each pair of pages makes one leaf.
        pub open spec fn inward(t: FoldCellTemplate, w: int) -> int {
            if t.half is Front { t.offset as int } else { w - 1 - t.offset }
        }

        pub open spec fn is_depth(t: FoldCellTemplate, pps: usize, d: usize) -> bool {
            let w = pps as int / 2;
            2 * d <= inward(t, w) < 2 * (d + 1) && 2 * d < w
        }

        pub open spec fn valid_address(t: FoldCellTemplate, n: usize, pps: usize, s: usize) -> bool {
            let w = pps as int / 2;
            t.offset < w && (s + 1) * w * 2 <= n
        }

        pub open spec fn is_page(t: FoldCellTemplate, n: usize, pps: usize, s: usize, p: usize) -> bool {
            let w = pps as int / 2;
            let front = p < n as int / 2;
            let from_edge = if front { p as int } else { n - p - 1 };
            let position = inward(t, w);
            &&& p < n
            &&& front == (t.half is Front)
            &&& from_edge == s * w + position
        }

        pub(super) proof fn each_cell_is_valid(
            cs: Seq<FoldCellTemplate>, n: usize, pps: usize, sheets: usize, i: int, s: usize,
        )
            requires
                entries(cs, pps as int / 2),
                n == sheets * (pps as int / 2) * 2,
                0 <= i < cs.len(), s < sheets,
            ensures valid_address(cs[i], n, pps, s),
        {
            lemma_mul_inequality(s + 1, sheets as int, pps as int / 2);
        }

        // Two different sheets or cells cannot print the same page.
        #[verifier::nonlinear]
        proof fn unique_address(
            n: usize, pps: usize, p: usize,
            a: FoldCellTemplate, s: usize, b: FoldCellTemplate, t: usize,
        )
            requires
                valid_address(a, n, pps, s), valid_address(b, n, pps, t),
                is_page(a, n, pps, s, p), is_page(b, n, pps, t, p),
            ensures a.half == b.half, a.offset == b.offset, s == t,
        {}

        #[verifier::nonlinear]
        pub(super) proof fn unique_page(n: usize, pps: usize, p: usize, q: usize, a: FoldCellTemplate, s: usize)
            requires valid_address(a, n, pps, s), is_page(a, n, pps, s, p), is_page(a, n, pps, s, q),
            ensures p == q,
        {}

        proof fn unique_cell(
            cs: Seq<FoldCellTemplate>, n: usize, pps: usize, p: usize,
            i: int, s: usize, j: int, t: usize,
        )
            requires
                entries(cs, pps as int / 2),
                0 <= i < cs.len(), 0 <= j < cs.len(),
                valid_address(cs[i], n, pps, s), is_page(cs[i], n, pps, s, p),
                valid_address(cs[j], n, pps, t), is_page(cs[j], n, pps, t, p),
            ensures i == j, s == t,
        {
            unique_address(n, pps, p, cs[i], s, cs[j], t);
        }

        // The quotient of a distance from the edge lies inside the signature.
        proof fn sheet_bounds(n: usize, w: int, sheets: usize, d: int, q: int, r: int)
            requires n == sheets * w * 2, 0 <= d < n as int / 2, d == q * w + r, 0 <= r < w,
            ensures 0 <= q < sheets, (q + 1) * w * 2 <= n,
        {
            if q < 0 {
                lemma_mul_inequality(q, -1, w);
                assert(false);
            }
            if q >= sheets {
                lemma_mul_inequality(sheets as int, q, w);
                assert(false);
            }
            lemma_mul_inequality(q + 1, sheets as int, w);
        }

        proof fn slot_index(cs: Seq<FoldCellTemplate>, h: SheetHalf, offset: int)
            requires contains_slot(cs, h, offset)
            ensures exists|i: int| 0 <= i < cs.len()
                && #[trigger] cs[i].half == h && cs[i].offset == offset
            decreases cs.len()
        {
            if cs[0].half == h && cs[0].offset == offset {
                assert(cs[0].half == h);
            } else {
                let rest = cs.drop_first();
                slot_index(rest, h, offset);
                let i = choose|i: int| 0 <= i < rest.len()
                    && #[trigger] rest[i].half == h && rest[i].offset == offset;
                assert(cs[i + 1] == rest[i]);
            }
        }

        // Invert the mapping. Quotient gives the nested sheet index,
        // remainder gives the slot on it. Pick an actual entry in the table.
        pub(crate) proof fn every_page(cs: Seq<FoldCellTemplate>, n: usize, pps: usize, p: usize, sheets: usize)
            requires
                entries(cs, pps as int / 2), pps >= 2,
                n % 2 == 0, n == sheets * (pps as int / 2) * 2, p < n,
            ensures exists|i: int, s: usize| 0 <= i < cs.len() && s < sheets
                && valid_address(cs[i], n, pps, s) && #[trigger] is_page(cs[i], n, pps, s, p)
        {
            let w = pps as int / 2;
            let front = p < n as int / 2;
            let distance = if front { p as int } else { n - p - 1 };
            lemma_fundamental_div_mod(distance, w);
            lemma_mod_bound(distance, w);
            sheet_bounds(n, w, sheets, distance, distance / w, distance % w);
            let sheet = (distance / w) as usize;
            let offset = if front { distance % w } else { w - 1 - distance % w };
            let half = if front { SheetHalf::Front } else { SheetHalf::Back };
            slot_index(cs, half, offset);
            let i = choose|i: int| 0 <= i < cs.len()
                && #[trigger] cs[i].half == half && cs[i].offset == offset;
            assert(valid_address(cs[i], n, pps, sheet) && is_page(cs[i], n, pps, sheet, p));
        }
    }
}
