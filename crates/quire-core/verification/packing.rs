//! Signature schedules and the map from folded positions to reading pages.
//!
//! For schedules, n counts sheets, cap is the sheet limit per signature,
//! and k counts new signatures. For page selection, pps counts pages per sheet.
//! Only the executable functions in the included Rust source run in Quire.

#[vstd::prelude::verus_verify]
mod signatures {
    use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_bound};
    use vstd::arithmetic::mul::lemma_mul_inequality;
    use vstd::prelude::*;

    include!("../src/impose/packing.rs");

    verus! {
        // Applies both to slots packed onto sheets and sheets packed into signatures.
        pub open spec fn minimal_groups(n: usize, cap: usize, k: usize) -> bool {
            &&& 1 <= k
            &&& n <= k * cap
            &&& k == 1 || (k - 1) * cap < n
            &&& (k == 1) == (n <= cap)
            &&& n > 0 ==> k <= n && k * cap < n + cap
        }

        // Expected number of sheets in the first i new signatures.
        pub open spec fn prefix(n: usize, cap: usize, k: usize, i: int, balanced: bool) -> int {
            let n = n as int;
            let k = k as int;
            if balanced {
                i * (n / k) + if i < n % k { i } else { n % k }
            } else if i < k {
                i * cap
            } else {
                n
            }
        }

        pub open spec fn span(
            n: usize, cap: usize, k: usize, i: int, balanced: bool, size: usize,
        ) -> bool {
            &&& 1 <= size <= cap
            &&& size == prefix(n, cap, k, i + 1, balanced) - prefix(n, cap, k, i, balanced)
            &&& balanced ==> n / k <= size <= n / k + 1
            &&& !balanced && i + 1 < k ==> size == cap
        }

        // A custom prefix is already in the vector when the loop starts.
        pub open spec fn schedule_prefix(
            original: Seq<usize>, sizes: Seq<usize>, n: usize, cap: usize, k: usize, balanced: bool,
        ) -> bool {
            &&& n > 0 && cap > 0
            &&& minimal_groups(n, cap, k)
            &&& original.len() <= sizes.len() <= original.len() + k
            &&& forall|i: int| 0 <= i < original.len() ==> #[trigger] sizes[i] == original[i]
            &&& forall|i: int| original.len() <= i < sizes.len() ==>
                span(n, cap, k, i - original.len(), balanced, #[trigger] sizes[i])
        }

        pub open spec fn schedule(
            original: Seq<usize>, sizes: Seq<usize>, n: usize, cap: usize, balanced: bool,
        ) -> bool {
            let k = sizes.len() - original.len();
            &&& 0 <= k <= usize::MAX
            &&& schedule_prefix(original, sizes, n, cap, k as usize, balanced)
        }

        // Actual sheet count in the first i entries of the resulting vector.
        spec fn allocated(sizes: Seq<usize>, i: int) -> int
            recommends 0 <= i <= sizes.len(),
            decreases i,
        {
            if i <= 0 { 0 } else { allocated(sizes, i - 1) + sizes[i - 1] }
        }

        proof fn prefix_is_exact(
            original: Seq<usize>, sizes: Seq<usize>, n: usize, cap: usize, k: usize,
            balanced: bool, i: int,
        )
            requires
                schedule_prefix(original, sizes, n, cap, k, balanced),
                original.len() <= i <= sizes.len(),
            ensures
                allocated(sizes, i) == allocated(sizes, original.len() as int)
                    + prefix(n, cap, k, i - original.len(), balanced),
            decreases i - original.len(),
        {
            if i > original.len() {
                prefix_is_exact(original, sizes, n, cap, k, balanced, i - 1);
            } else {
                lemma_mod_bound(n as int, k as int);
                assert(prefix(n, cap, k, 0, balanced) == 0);
            }
        }

        proof fn covers_book(
            original: Seq<usize>, sizes: Seq<usize>, n: usize, cap: usize, balanced: bool,
        )
            requires schedule(original, sizes, n, cap, balanced),
            ensures allocated(sizes, sizes.len() as int) == allocated(sizes, original.len() as int) + n,
        {
            let k = sizes.len() - original.len();
            prefix_is_exact(original, sizes, n, cap, k as usize, balanced, sizes.len() as int);
            lemma_mod_bound(n as int, k);
            lemma_fundamental_div_mod(n as int, k);
        }

        // With the minimum sheet count as the target, one signature suffices.
        proof fn one_booklet(
            pages: usize, pps: usize, sheets: usize, sizes: Seq<usize>, balanced: bool,
        )
            requires
                pps > 0, pages > 0, minimal_groups(pages, pps, sheets),
                schedule(Seq::empty(), sizes, sheets, sheets, balanced),
            ensures
                sizes.len() == 1, sizes[0] == sheets,
                (sheets - 1) * pps < pages <= sheets * pps < pages + pps,
        {
            covers_book(Seq::empty(), sizes, sheets, sheets, balanced);
            reveal_with_fuel(allocated, 2);
        }

        pub open spec fn matches_selection(slot: int, start: usize, count: usize, page: Option<usize>) -> bool {
            match page {
                Some(p) => p < count && slot == start + p,
                None => slot < start || slot >= start + count,
            }
        }

        // Any schedule, including a uniform or custom one, counts positions
        // from the same origin. A signature starts after its predecessors.
        spec fn offset(sizes: Seq<usize>, pps: usize, i: int) -> int {
            allocated(sizes, i) * pps
        }

        #[verifier::nonlinear]
        proof fn offset_step(sizes: Seq<usize>, pps: usize, i: int)
            requires 0 <= i < sizes.len(),
            ensures offset(sizes, pps, i + 1) == offset(sizes, pps, i) + sizes[i] * pps,
        {}

        proof fn ordered_offsets(sizes: Seq<usize>, pps: usize, i: int, j: int)
            requires 0 <= i <= j <= sizes.len(),
            ensures offset(sizes, pps, i) <= offset(sizes, pps, j),
            decreases j - i,
        {
            if i < j {
                ordered_offsets(sizes, pps, i, j - 1);
                lemma_mul_inequality(allocated(sizes, j - 1), allocated(sizes, j), pps as int);
            }
        }

        spec fn contains(sizes: Seq<usize>, pps: usize, i: int, slot: int) -> bool {
            offset(sizes, pps, i) <= slot < offset(sizes, pps, i + 1)
        }

        proof fn locate(sizes: Seq<usize>, pps: usize, k: int, slot: int)
            requires 0 <= k <= sizes.len(), 0 <= slot < offset(sizes, pps, k),
            ensures exists|i: int| 0 <= i < k && #[trigger] contains(sizes, pps, i, slot),
            decreases k,
        {
            if k > 0 && slot < offset(sizes, pps, k - 1) {
                locate(sizes, pps, k - 1, slot);
            } else {
                assert(contains(sizes, pps, k - 1, slot));
            }
        }

        spec fn maps_to(
            sizes: Seq<usize>, pps: usize, start: usize, count: usize,
            i: int, local: usize, page: usize,
        ) -> bool {
            let base = offset(sizes, pps, i);
            &&& 0 <= i < sizes.len()
            &&& 0 <= base <= base + local <= usize::MAX
            &&& local < sizes[i] * pps
            &&& matches_selection(base + local, start, count, Some(page))
        }

        // Every reading page occurs in a representable slot after the blank prefix.
        proof fn every_page(
            sizes: Seq<usize>, pps: usize, start: usize, count: usize, page: usize,
        )
            requires
                page < count,
                start + count <= offset(sizes, pps, sizes.len() as int) <= usize::MAX,
            ensures exists|i: int, local: usize|
                #[trigger] maps_to(sizes, pps, start, count, i, local, page),
        {
            let slot = start + page;
            locate(sizes, pps, sizes.len() as int, slot);
            let i = choose|i: int| 0 <= i < sizes.len() && #[trigger] contains(sizes, pps, i, slot);
            ordered_offsets(sizes, pps, 0, i);
            offset_step(sizes, pps, i);
            let local = (slot - offset(sizes, pps, i)) as usize;
            assert(maps_to(sizes, pps, start, count, i, local, page));
        }

        // Strict order also rules out collisions across signatures.
        proof fn page_order(
            sizes: Seq<usize>, pps: usize, start: usize, count: usize,
            i: int, a: usize, p: usize, j: int, b: usize, q: usize,
        )
            requires
                maps_to(sizes, pps, start, count, i, a, p),
                maps_to(sizes, pps, start, count, j, b, q),
                i < j || (i == j && a < b),
            ensures p < q,
        {
            if i < j {
                offset_step(sizes, pps, i);
                ordered_offsets(sizes, pps, i + 1, j);
            }
        }
    }
}
