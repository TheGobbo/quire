//! The print order of complete sides, including the cells they carry.

#[vstd::prelude::verus_verify]
pub(crate) mod model {
    include!("../src/model/imposition/duplex.rs");
}

use crate::packing::model::ImpositionSpec;
use crate::signature::SignaturePlan;
use model::DuplexMode;

#[vstd::prelude::verus_verify]
pub(crate) mod sides {
    use crate::orientation;
    use vstd::prelude::*;
    use vstd::std_specs::iter::filter_keep;
    include!("../src/impose/duplex.rs");

    verus! {
        pub open spec fn prints(mode: DuplexMode, back: bool) -> bool {
            if back { !(mode is FrontsOnly) } else { !(mode is BacksOnly) }
        }

        pub open spec fn included(side: SheetSide, mode: DuplexMode, chosen: Option<usize>) -> bool {
            &&& chosen.is_none() || side.sig_index + 1 == chosen.unwrap()
            &&& prints(mode, side.is_back)
        }

        pub open spec fn ordered(
            all: Seq<SheetSide>, mode: DuplexMode, reverse: bool, chosen: Option<usize>,
        ) -> Seq<SheetSide> {
            let selected = all.filter(|s: SheetSide| included(s, mode, chosen));
            match mode {
                DuplexMode::Duplex | DuplexMode::FrontsOnly => selected,
                DuplexMode::BacksOnly => if reverse { selected.reverse() } else { selected },
                DuplexMode::ManualDuplex => manual_order(selected, reverse),
            }
        }

        // Recover the original side, including all its cells, from any pass.
        pub(crate) proof fn from_input(all: Seq<SheetSide>, mode: DuplexMode, reverse: bool, i: int)
            requires 0 <= i < ordered(all, mode, reverse, None).len(),
            ensures ({
                let side = ordered(all, mode, reverse, None)[i];
                &&& all.contains(side)
                &&& prints(mode, side.is_back)
            }),
        {
            let keep = |s: SheetSide| included(s, mode, None);
            let selected = all.filter(keep);
            let side = ordered(all, mode, reverse, None)[i];
            if mode is ManualDuplex {
                let count = stack(selected, false).len() as int;
                if i < count {
                    assert(stack(selected, false)[i] == side);
                    selected.lemma_filter_contains_rev(|s: SheetSide| s.is_back == false, side);
                } else {
                    let backs = stack(selected, true);
                    let j = if reverse { count + backs.len() - 1 - i } else { i - count };
                    assert(backs[j] == side);
                    selected.lemma_filter_contains_rev(|s: SheetSide| s.is_back == true, side);
                }
            } else if mode is BacksOnly && reverse {
                assert(selected[selected.len() - 1 - i] == side);
            }
            assert(selected.contains(side));
            let index = choose|k: int| 0 <= k < selected.len() && selected[k] == side;
            all.lemma_filter_pred(keep, index);
            all.lemma_filter_contains_rev(keep, side);
        }

        proof fn all_kept(all: Seq<SheetSide>, mode: DuplexMode)
            requires mode is Duplex || mode is ManualDuplex,
            ensures all.filter(|s: SheetSide| included(s, mode, None)) == all,
            decreases all.len(),
        {
            reveal(Seq::filter);
            if all.len() > 0 {
                all_kept(all.drop_last(), mode);
                assert(all.drop_last().push(all.last()) =~= all);
            }
        }

        // Verus records a bit per input to Iterator::filter. A kept side's rank
        // is the number of earlier set bits. The closure contract is available
        // at that rank once collect consumes the whole iterator.
        proof fn filter_order(
            all: Seq<SheetSide>, keep: Seq<bool>, mode: DuplexMode, chosen: Option<usize>,
        )
            requires
                all.len() <= keep.len(),
                forall|i: int| 0 <= i < all.len() && !#[trigger] keep[i] ==> !included(all[i], mode, chosen),
                forall|i: int| 0 <= i < all.len() && #[trigger] keep[i] &&
                    all.take(i).filter_index(|j: int| keep[j]).len() < all.filter_index(|j: int| keep[j]).len()
                    ==> included(all[i], mode, chosen),
            ensures all.filter_index(|j: int| keep[j]) == all.filter(|s: SheetSide| included(s, mode, chosen)),
            decreases all.len(),
        {
            reveal(Seq::filter_index);
            reveal(Seq::filter);
            if all.len() > 0 {
                let prior = all.drop_last();
                let last = all.len() - 1;
                assert(prior =~= all.take(last));
                assert forall|i: int| 0 <= i < prior.len() implies prior.take(i) =~= all.take(i) by {}
                assert(keep[last] == included(all[last], mode, chosen));
                filter_order(prior, keep, mode, chosen);
            }
        }

        pub open spec fn stack(sides: Seq<SheetSide>, back: bool) -> Seq<SheetSide> {
            sides.filter(|s: SheetSide| s.is_back == back)
        }

        pub open spec fn manual_order(sides: Seq<SheetSide>, reverse: bool) -> Seq<SheetSide> {
            let backs = stack(sides, true);
            stack(sides, false) + if reverse { backs.reverse() } else { backs }
        }

        spec fn stacks(
            sides: Seq<SheetSide>, i: int, fronts: Seq<SheetSide>, backs: Seq<SheetSide>,
        ) -> bool {
            &&& fronts =~= stack(sides.take(i), false)
            &&& backs =~= stack(sides.take(i), true)
            &&& i == sides.len() ==> sides.take(i) =~= sides
        }

        proof fn next_side(sides: Seq<SheetSide>, i: int)
            requires 0 <= i < sides.len(),
            ensures
                i + 1 == sides.len() ==> sides.take(i + 1) =~= sides,
                forall|back: bool| #[trigger] stack(sides.take(i + 1), back) ==
                    if sides[i].is_back == back {
                        stack(sides.take(i), back).push(sides[i])
                    } else {
                        stack(sides.take(i), back)
                    },
        {
            assert(sides.take(i + 1) =~= sides.take(i).push(sides[i]));
            sides.take(i).lemma_filter_push(sides[i], |s: SheetSide| s.is_back == true);
            sides.take(i).lemma_filter_push(sides[i], |s: SheetSide| s.is_back == false);
        }
    }
}
