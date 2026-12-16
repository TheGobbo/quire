//! Signature schedules and the map from folded positions to reading pages.
//!
//! For schedules, n counts sheets, cap is the sheet limit per signature,
//! and k counts new signatures. For page selection, pps counts pages per sheet.
//! Only the executable functions in the included Rust source run in Quire.

use crate::fold::layout::binding;
use crate::signature::{BlankPlacement, SignaturePlan};
use model::{ImpositionSpec, MAX_FLYLEAVES, MAX_SHEETS_PER_SIGNATURE};

#[vstd::prelude::verus_verify]
pub(crate) mod model {
    use crate::duplex::model as duplex;
    use crate::orientation;
    use crate::signature;
    use vstd::prelude::*;
    include!("../src/model/imposition.rs");
    verus! {
        // The largest fold has 32 pages. Check the actual admission limits
        // against usize on both supported word sizes.
        pub(super) proof fn limits()
            ensures
                1 <= MAX_SHEETS_PER_SIGNATURE,
                MAX_PREVIEW_LOGICAL_PAGES + 4 * MAX_FLYLEAVES + MAX_SHEETS_PER_SIGNATURE * 32 <= usize::MAX,
                MAX_PAGE_RANGE_PAGES <= MAX_PREVIEW_LOGICAL_PAGES,
                MAX_CUSTOM_SIGNATURES * MAX_SHEETS_PER_SIGNATURE * 32 <= usize::MAX,
        {}
    }
}

#[vstd::prelude::verus_verify]
pub(crate) mod signatures {
    use super::model::{MAX_CUSTOM_SIGNATURES, MAX_PAGE_RANGE_PAGES, MAX_PREVIEW_LOGICAL_PAGES};
    use crate::fold::layout::binding::capacity;
    use crate::page_range::selection;
    use crate::signature::{first_page, indexed, resolves};
    use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_bound};
    use vstd::arithmetic::mul::lemma_mul_inequality;
    use vstd::prelude::*;

    include!("../src/impose/packing.rs");

    verus! {
        // Selections count occurrences. Without one, all source pages are used.
        pub(crate) open spec fn count(total: usize, sources: Option<Vec<usize>>) -> int {
            match sources { Some(pages) => pages.len() as int, None => total as int }
        }

        pub(crate) open spec fn room(total: usize, sources: Option<Vec<usize>>, spec: ImpositionSpec) -> bool {
            let pps = capacity(spec.format);
            &&& count(total, sources) + 4 * MAX_FLYLEAVES + MAX_SHEETS_PER_SIGNATURE * pps <= usize::MAX
            &&& spec.custom_signatures.is_some() ==>
                spec.custom_signatures.unwrap().len() * MAX_SHEETS_PER_SIGNATURE * pps <= usize::MAX
        }

        // A bounded selection can come from a much longer document. With no
        // selection, the preview limit bounds the full logical page count.
        proof fn document_fits(
            segments: Seq<selection::PageRangeSegment>, total: usize,
            sources: Option<Vec<usize>>, spec: ImpositionSpec,
        )
            requires
                match sources {
                    Some(pages) => selection::exact(segments, total, MAX_PAGE_RANGE_PAGES, Ok(pages)),
                    None => total <= MAX_PREVIEW_LOGICAL_PAGES,
                },
                spec.custom_signatures.is_some() ==> spec.custom_signatures.unwrap().len() <= MAX_CUSTOM_SIGNATURES,
            ensures room(total, sources, spec),
        {
            super::model::limits();
            let pps = capacity(spec.format);
            let limit = MAX_SHEETS_PER_SIGNATURE as int;
            assert(0 < pps <= 32);
            lemma_mul_inequality(pps, 32, limit);
            if let Some(entries) = spec.custom_signatures {
                lemma_mul_inequality(entries.len() as int, MAX_CUSTOM_SIGNATURES as int, limit);
                lemma_mul_inequality(pps, 32, entries.len() * limit);
            }
        }

        pub(crate) open spec fn planned(
            total: usize, sources: Option<Vec<usize>>, spec: ImpositionSpec, plan: SignaturePlan,
        ) -> bool {
            &&& packed(plan, spec.blank_placement)
            &&& plan.source_page_indices == sources
            &&& plan.logical_pages == count(total, sources)
            &&& plan.pages_per_sheet == capacity(spec.format)
            &&& honors_settings(spec, plan)
        }

        pub(crate) closed spec fn honors_settings(spec: ImpositionSpec, plan: SignaturePlan) -> bool {
            let placed = plan.logical_pages + plan.front_flyleaf_pages + plan.back_flyleaf_pages;
            &&& placed <= usize::MAX
            &&& occupied(plan.logical_pages, spec.front_flyleaves, spec.back_flyleaves, MAX_FLYLEAVES,
                PageCounts { total: placed as usize, front: plan.front_flyleaf_pages, back: plan.back_flyleaf_pages })
            &&& minimal_groups(placed as usize, plan.pages_per_sheet, plan.minimum_sheets)
            &&& dispatched(plan.minimum_sheets, spec.sheets_per_signature, MAX_SHEETS_PER_SIGNATURE,
                spec.custom_signatures, spec.uniform_signatures, spec.balance_signatures,
                (plan.sheets_per_sig, plan.total_sheets))
        }

        // The sheet count may round up once for a partial sheet, then once
        // for a uniform signature. A custom schedule can exceed either count.
        proof fn schedule_fits(
            total: usize, sources: Option<Vec<usize>>, spec: ImpositionSpec, logical: usize,
            pps: usize, content: PageCounts, minimum: usize,
        )
            requires
                room(total, sources, spec), logical == count(total, sources),
                pps == capacity(spec.format),
                occupied(logical, spec.front_flyleaves, spec.back_flyleaves, MAX_FLYLEAVES, content),
                minimal_groups(content.total, pps, minimum),
            ensures
                MAX_SHEETS_PER_SIGNATURE > 0,
                minimum + MAX_SHEETS_PER_SIGNATURE - 1 <= usize::MAX,
                (minimum + MAX_SHEETS_PER_SIGNATURE - 1) * pps <= usize::MAX,
                spec.custom_signatures.is_some() ==> prefixes_fit(spec.custom_signatures.unwrap()@, MAX_SHEETS_PER_SIGNATURE),
        {
            super::model::limits();
            assert(pps >= 1);
            assert(minimum * pps <= content.total + pps);
            assert((minimum + MAX_SHEETS_PER_SIGNATURE - 1) * pps <= usize::MAX) by (nonlinear_arith)
                requires
                    minimum * pps <= content.total + pps,
                    content.total + MAX_SHEETS_PER_SIGNATURE * pps <= usize::MAX;
            lemma_mul_inequality(1, pps as int, minimum + MAX_SHEETS_PER_SIGNATURE - 1);
            if let Some(entries) = spec.custom_signatures {
                lemma_mul_inequality(1, pps as int, entries.len() * MAX_SHEETS_PER_SIGNATURE);
                custom_totals_fit(entries@, MAX_SHEETS_PER_SIGNATURE);
            }
        }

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
        pub(crate) open spec fn allocated(sizes: Seq<usize>, i: int) -> int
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

        pub(super) open spec fn capped(raw: usize, limit: usize) -> usize {
            if raw == 0 { 1 } else if raw > limit { limit } else { raw }
        }

        pub(super) open spec fn adjusted(entries: Seq<usize>, limit: usize) -> Seq<usize> {
            Seq::new(entries.len(), |i: int| capped(entries[i], limit))
        }

        // A custom schedule can overfill the book. Its running totals must fit.
        pub(super) open spec fn prefixes_fit(entries: Seq<usize>, limit: usize) -> bool {
            forall|i: int| 0 <= i < entries.len() ==>
                allocated(adjusted(entries, limit), i) + capped(#[trigger] entries[i], limit) <= usize::MAX
        }

        pub(super) open spec fn measured(
            entries: Seq<usize>, limit: usize, i: int, sizes: Seq<usize>, covered: usize,
        ) -> bool {
            let wanted = adjusted(entries, limit);
            &&& limit > 0
            &&& prefixes_fit(entries, limit)
            &&& 0 <= i <= entries.len()
            &&& sizes =~= wanted.take(i)
            &&& i == entries.len() ==> sizes =~= wanted
            &&& covered == allocated(wanted, i)
        }

        pub(super) open spec fn explicit(custom: Option<Vec<usize>>, limit: usize) -> Seq<usize> {
            match custom { Some(s) => adjusted(s@, limit), None => Seq::empty() }
        }

        // Compare the actual schedule with the clamped custom plan first,
        // then uniform padding, then the fixed or balanced automatic spans.
        pub(super) open spec fn dispatched(
            sheets: usize, target: usize, limit: usize, custom: Option<Vec<usize>>,
            uniform: bool, balanced: bool, plan: (Vec<usize>, usize),
        ) -> bool {
            let cap = capped(target, limit);
            let sizes = plan.0@;
            let total = plan.1;
            let original = explicit(custom, limit);
            let covered = allocated(original, original.len() as int);
            &&& 0 < sizes.len() <= usize::MAX
            &&& sheets <= total
            &&& if original.len() != 0 {
                if covered >= sheets {
                    sizes == original && total == covered
                } else {
                    &&& schedule(original, sizes, (sheets - covered) as usize, original.last(), false)
                    &&& total == sheets
                }
            } else if uniform {
                &&& minimal_groups(sheets, cap, sizes.len() as usize)
                &&& forall|i: int| 0 <= i < sizes.len() ==> #[trigger] sizes[i] == cap
                &&& total == sizes.len() * cap
            } else {
                &&& schedule(Seq::empty(), sizes, sheets, cap, balanced)
                &&& total == sheets
            }
        }

        // For uniform signatures the lower and upper bounds coincide.
        #[verifier::nonlinear]
        proof fn sum_bounds(sizes: Seq<usize>, i: int, low: usize, high: usize)
            requires
                0 <= i <= sizes.len(),
                forall|j: int| 0 <= j < i ==> low <= #[trigger] sizes[j] <= high,
            ensures i * low <= allocated(sizes, i) <= i * high,
            decreases i,
        {
            if i > 0 {
                sum_bounds(sizes, i - 1, low, high);
            }
        }

        // It suffices that the number of custom entries times the per-entry
        // limit fits, regardless of the raw values.
        proof fn custom_totals_fit(entries: Seq<usize>, limit: usize)
            requires limit > 0, entries.len() * limit <= usize::MAX,
            ensures prefixes_fit(entries, limit),
        {
            let sizes = adjusted(entries, limit);
            assert forall|i: int| 0 <= i < entries.len() implies
                allocated(sizes, i) + capped(#[trigger] entries[i], limit) <= usize::MAX by {
                sum_bounds(sizes, i + 1, 1, limit);
                lemma_mul_inequality(i + 1, entries.len() as int, limit as int);
            }
        }

        proof fn prefix_sum_is_preserved(a: Seq<usize>, b: Seq<usize>, i: int)
            requires
                0 <= i <= a.len(), i <= b.len(),
                forall|j: int| 0 <= j < i ==> #[trigger] a[j] == b[j],
            ensures allocated(a, i) == allocated(b, i),
            decreases i,
        {
            if i > 0 {
                prefix_sum_is_preserved(a, b, i - 1);
            }
        }

        proof fn schedule_total(
            sheets: usize, target: usize, limit: usize, custom: Option<Vec<usize>>,
            uniform: bool, balanced: bool, plan: (Vec<usize>, usize),
        )
            requires
                sheets > 0, limit > 0,
                dispatched(sheets, target, limit, custom, uniform, balanced, plan),
            ensures
                allocated(plan.0@, plan.0.len() as int) == plan.1,
                forall|i: int| 0 <= i < plan.0.len() ==> 1 <= #[trigger] plan.0@[i] <= limit,
        {
            let sizes = plan.0@;
            let cap = capped(target, limit);
            let original = explicit(custom, limit);
            let covered = allocated(original, original.len() as int);
            if original.len() != 0 {
                sum_bounds(original, original.len() as int, 1, limit);
                if covered < sheets {
                    covers_book(original, sizes, (sheets - covered) as usize, original.last(), false);
                    prefix_sum_is_preserved(original, sizes, original.len() as int);
                }
            } else if uniform {
                sum_bounds(sizes, sizes.len() as int, cap, cap);
            } else {
                covers_book(Seq::empty(), sizes, sheets, cap, balanced);
            }
        }

        // The padded length used for blank placement is the offset just
        // past the last signature, even for an oversized custom schedule.
        proof fn planned_capacity(
            occupied: usize, pps: usize, sheets: usize, target: usize, limit: usize,
            custom: Option<Vec<usize>>, uniform: bool, balanced: bool, plan: (Vec<usize>, usize),
        )
            requires
                pps > 0, limit > 0, minimal_groups(occupied, pps, sheets),
                dispatched(sheets, target, limit, custom, uniform, balanced, plan),
                plan.1 * pps <= usize::MAX,
            ensures occupied <= offset(plan.0@, pps, plan.0.len() as int) == plan.1 * pps,
        {
            schedule_total(sheets, target, limit, custom, uniform, balanced, plan);
            lemma_mul_inequality(sheets as int, plan.1 as int, pps as int);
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

        pub(crate) open spec fn can_preview(plan: SignaturePlan, offset: usize, position: usize) -> bool {
            &&& indexed(plan)
            &&& first_page(plan) <= usize::MAX
            &&& offset + position - 1 <= usize::MAX
            &&& plan.source_page_indices.is_some() ==>
                crate::page_range::selection::bounded(plan.source_page_indices.unwrap()@, usize::MAX)
        }

        // Preview labels use one-based page numbers on both sides of the lookup.
        pub(crate) open spec fn displays(
            plan: SignaturePlan, offset: usize, position: usize, shown: Option<usize>,
        ) -> bool {
            let logical = offset + position - 1 - first_page(plan);
            match shown {
                Some(p) => position > 0 && p > 0 && 0 <= logical < plan.logical_pages
                    && resolves(plan, logical as usize, (p - 1) as usize),
                None => position == 0 || logical < 0 || logical >= plan.logical_pages,
            }
        }

        // Any schedule, including a uniform or custom one, counts positions
        // from the same origin. A signature starts after its predecessors.
        pub(crate) open spec fn offset(sizes: Seq<usize>, pps: usize, i: int) -> int {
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

        pub(crate) open spec fn maps_to(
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
        pub(crate) proof fn every_page(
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
        pub(crate) proof fn page_order(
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

        pub(super) open spec fn occupied(
            logical: usize, front: usize, back: usize, limit: usize, pages: PageCounts,
        ) -> bool {
            &&& pages.front == 2 * if front < limit { front } else { limit }
            &&& pages.back == 2 * if back < limit { back } else { limit }
            &&& pages.total == pages.front + logical + pages.back
            &&& pages.front % 2 == 0 && pages.back % 2 == 0
        }

        pub(super) open spec fn distribution(
            blanks: usize, front: usize, back: usize, pages: PageCounts,
        ) -> bool {
            let leaves = blanks as int / 2;
            &&& pages.front + pages.back == blanks == pages.total
            &&& pages.front % 2 == 0
            &&& pages.back % 2 == blanks % 2
            &&& front <= back ==> pages.front / 2 == leaves * front / (front + back)
            &&& front > back ==> pages.back / 2 == leaves * back / (front + back)
        }

        // The planner passes the actual schedule and the two flyleaf counts.
        pub(super) open spec fn ready_to_pack(
            logical: usize, sources: Option<Vec<usize>>, pps: usize,
            content: PageCounts, minimum: usize, schedule: (Vec<usize>, usize),
        ) -> bool {
            &&& sources.is_some() ==> sources.unwrap().len() == logical
            &&& content.front % 2 == 0 && content.back % 2 == 0
            &&& content.total == content.front + logical + content.back
            &&& pps > 0 && pps % 2 == 0
            &&& minimal_groups(content.total, pps, minimum)
            &&& minimum <= schedule.1
            &&& content.total <= offset(schedule.0@, pps, schedule.0.len() as int)
                == schedule.1 * pps <= usize::MAX
        }

        // Custom padding and uniform padding are alternatives. Only the
        // larger bound needs to fit, even for an oversized custom schedule.
        proof fn ready_after_schedule(
            logical: usize, sources: Option<Vec<usize>>, spec: ImpositionSpec,
            content: PageCounts, pps: usize, minimum: usize, schedule: (Vec<usize>, usize),
        )
            requires
                sources.is_some() ==> sources.unwrap().len() == logical,
                occupied(logical, spec.front_flyleaves, spec.back_flyleaves, MAX_FLYLEAVES, content),
                pps > 0, pps % 2 == 0, minimal_groups(content.total, pps, minimum),
                dispatched(minimum, spec.sheets_per_signature, MAX_SHEETS_PER_SIGNATURE, spec.custom_signatures,
                    spec.uniform_signatures, spec.balance_signatures, schedule),
                (minimum + MAX_SHEETS_PER_SIGNATURE - 1) * pps <= usize::MAX,
                spec.custom_signatures.is_some() ==>
                    spec.custom_signatures.unwrap().len() * MAX_SHEETS_PER_SIGNATURE * pps <= usize::MAX,
            ensures ready_to_pack(logical, sources, pps, content, minimum, schedule),
        {
            super::model::limits();
            let limit = MAX_SHEETS_PER_SIGNATURE;
            let original = explicit(spec.custom_signatures, limit);
            if schedule.1 > minimum + limit - 1 {
                assert(original.len() > 0);
                sum_bounds(original, original.len() as int, 1, limit);
                lemma_mul_inequality(schedule.1 as int, original.len() * limit, pps as int);
            } else {
                lemma_mul_inequality(schedule.1 as int, minimum + limit - 1, pps as int);
            }
            planned_capacity(content.total, pps, minimum, spec.sheets_per_signature, limit,
                spec.custom_signatures, spec.uniform_signatures, spec.balance_signatures, schedule);
        }

        // Specify the number of leading leaves, independently of the weight pairs.
        pub(crate) open spec fn leading_leaves(blanks: usize, placement: BlankPlacement) -> int {
            let leaves = blanks as int / 2;
            match placement {
                BlankPlacement::AllAtBack => 0,
                BlankPlacement::MoreInBack => leaves / 3,
                BlankPlacement::Split => leaves / 2,
                BlankPlacement::MoreInFront => (2 * leaves + 2) / 3,
                BlankPlacement::AllAtFront => leaves,
            }
        }

        pub(crate) open spec fn packed(plan: SignaturePlan, placement: BlankPlacement) -> bool {
            let sizes = plan.sheets_per_sig@;
            let pps = plan.pages_per_sheet;
            let start = first_page(plan);
            &&& indexed(plan)
            &&& plan.padded_pages == offset(sizes, pps, sizes.len() as int) == plan.total_sheets * pps
            &&& plan.leading_blank_pages == 2 * leading_leaves(plan.blank_pages, placement)
            &&& plan.leading_blank_pages + plan.trailing_blank_pages == plan.blank_pages
            &&& start % 2 == 0
            &&& plan.trailing_blank_pages % 2 == plan.logical_pages % 2
            &&& start + plan.logical_pages + plan.trailing_blank_pages + plan.back_flyleaf_pages
                == plan.padded_pages
        }

        // Page one stays on a recto. On an odd-length book the unmatched
        // blank verso must follow the reading pages.
        proof fn recto_and_conservation(
            logical: usize, content: PageCounts, pps: usize, sheets: usize, padded: usize,
            front_weight: usize, back_weight: usize, padding: PageCounts,
        )
            requires
                content.total == content.front + logical + content.back,
                content.front % 2 == 0, content.back % 2 == 0,
                pps % 2 == 0, padded == sheets * pps, padding.total + content.total == padded,
                distribution(padding.total, front_weight, back_weight, padding),
            ensures
                (content.front + padding.front) % 2 == 0,
                padding.back % 2 == logical % 2,
                content.front + padding.front + logical + padding.back + content.back == padded,
                content.front + padding.front + logical <= padded,
        {
            assert(padded == 2 * (sheets * (pps as int / 2))) by (nonlinear_arith)
                requires padded == sheets * pps, pps == 2 * (pps as int / 2);
        }

        proof fn placements(
            blanks: usize, at_back: PageCounts, more_back: PageCounts, split: PageCounts,
            more_front: PageCounts, at_front: PageCounts,
        )
            requires
                distribution(blanks, 0, 1, at_back),
                distribution(blanks, 1, 2, more_back),
                distribution(blanks, 1, 1, split),
                distribution(blanks, 2, 1, more_front),
                distribution(blanks, 1, 0, at_front),
            ensures
                at_back.front == 0, at_front.back == blanks % 2,
                more_back.front == 2 * ((blanks as int / 2) / 3),
                split.front == 2 * ((blanks as int / 2) / 2),
                more_front.front == 2 * ((2 * (blanks as int / 2) + 2) / 3),
                more_front.back == more_back.front + blanks % 2,
                more_back.back == more_front.front + blanks % 2,
                at_back.front <= more_back.front <= split.front <= more_front.front <= at_front.front,
        {}

        pub(crate) proof fn step_fits(sizes: Seq<usize>, pps: usize, index: int)
            requires
                offset(sizes, pps, sizes.len() as int) <= usize::MAX,
                0 <= index < sizes.len(),
            ensures
                0 <= offset(sizes, pps, index),
                offset(sizes, pps, index) + sizes[index] * pps
                    == offset(sizes, pps, index + 1) <= usize::MAX,
        {
            offset_step(sizes, pps, index);
            ordered_offsets(sizes, pps, 0, index);
            ordered_offsets(sizes, pps, index + 1, sizes.len() as int);
        }

        // The same cursor starts a reprint and advances after each emitted signature.
        pub(crate) open spec fn at_boundary(sizes: Seq<usize>, pps: usize, index: int, base: usize) -> bool {
            &&& 0 <= index <= sizes.len()
            &&& base == offset(sizes, pps, index)
            &&& offset(sizes, pps, sizes.len() as int) <= usize::MAX
        }

        pub(crate) open spec fn signature_range(
            sizes: Seq<usize>, pps: usize, chosen: Option<usize>, start: usize, end: usize, base: usize,
        ) -> bool {
            &&& start <= end <= sizes.len()
            &&& at_boundary(sizes, pps, start as int, base)
            &&& match chosen {
                Some(n) if 1 <= n <= sizes.len() => start + 1 == n && end == n,
                Some(_) => start == end,
                None => start == 0 && end == sizes.len(),
            }
        }

        // A reprint uses exactly the same local-to-logical mapping as the
        // corresponding position in the complete book, including padding.
        proof fn reprint_matches_book(
            sizes: Seq<usize>, pps: usize, chosen: usize, first: usize, end: usize, base: usize,
            local: usize, start: usize, count: usize, result: Option<usize>,
        )
            requires
                signature_range(sizes, pps, Some(chosen), first, end, base), first < end,
                local < sizes[first as int] * pps,
                matches_selection(base + local, start, count, result),
            ensures
                first + 1 == chosen, base + local <= usize::MAX,
                contains(sizes, pps, chosen - 1, base + local),
                match result {
                    Some(p) => maps_to(sizes, pps, start, count, chosen - 1, local, p),
                    None => base + local < start || base + local >= start + count,
                },
        {
            step_fits(sizes, pps, first as int);
        }
    }
}
