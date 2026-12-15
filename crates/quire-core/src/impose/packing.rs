// The optional Verus target checks these functions directly. Their predicates
// and proof boundaries live in verification/packing.rs and verification/README.md.

use super::{
    BlankPlacement, ImpositionSpec, MAX_FLYLEAVES, MAX_SHEETS_PER_SIGNATURE, SignaturePlan,
};

/// Pack the selected occurrences in their requested order, or the entire book.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires room(total_pages, source_page_indices, *spec),
    ensures planned(total_pages, source_page_indices, *spec, plan),
))]
pub(super) fn plan_pages(
    total_pages: usize,
    source_page_indices: Option<Vec<usize>>,
    spec: &ImpositionSpec,
) -> SignaturePlan {
    let logical_pages = match &source_page_indices {
        Some(pages) => pages.len(),
        None => total_pages,
    };
    let pps = spec.format.pages_per_sheet();
    let occupied = pages_with_flyleaves(
        logical_pages,
        spec.front_flyleaves,
        spec.back_flyleaves,
        MAX_FLYLEAVES,
    );
    let min_sheets = groups_needed(occupied.total, pps);

    #[cfg(verus_keep_ghost)]
    proof! {
        schedule_fits(total_pages, source_page_indices, *spec, logical_pages, pps, occupied, min_sheets);
    }
    let schedule = signature_schedule(min_sheets, spec, MAX_SHEETS_PER_SIGNATURE);
    #[cfg(verus_keep_ghost)]
    proof! {
        ready_after_schedule(logical_pages, source_page_indices, *spec, occupied, pps, min_sheets, schedule);
    }
    finish_plan(
        logical_pages,
        source_page_indices,
        pps,
        occupied,
        min_sheets,
        schedule,
        spec.blank_placement,
    )
}

/// Every plan has at least one sheet and one signature. Round up a partial
/// group without adding to the item count, which could overflow.
#[cfg_attr(verus_keep_ghost, verifier::nonlinear)]
#[cfg_attr(verus_keep_ghost, verus_spec(groups =>
    requires capacity > 0,
    ensures minimal_groups(items, capacity, groups),
))]
const fn groups_needed(items: usize, capacity: usize) -> usize {
    if items == 0 {
        1
    } else {
        (items - 1) / capacity + 1
    }
}

/// Explicit schedules take precedence. A short one continues at its last
/// gathering size, without rebalancing the custom entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        sheets > 0, limit > 0, sheets + limit - 1 <= usize::MAX,
        spec.custom_signatures.is_some() ==> prefixes_fit(spec.custom_signatures.unwrap()@, limit),
    ensures dispatched(sheets, spec.sheets_per_signature, limit, spec.custom_signatures,
        spec.uniform_signatures, spec.balance_signatures, result),
))]
fn signature_schedule(sheets: usize, spec: &ImpositionSpec, limit: usize) -> (Vec<usize>, usize) {
    let capacity = spec.sheets_per_signature.clamp(1, limit);
    match &spec.custom_signatures {
        Some(entries) if !entries.is_empty() => {
            let mut sizes = Vec::with_capacity(entries.len());
            let mut covered = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
                invariant measured(entries@, limit, iter.index@, sizes@, covered),
            ))]
            for &entry in entries {
                let size = entry.clamp(1, limit);
                sizes.push(size);
                covered += size;
            }
            if covered < sheets {
                let tail = *sizes.last().unwrap_or(&capacity);
                append_signatures(&mut sizes, sheets - covered, tail, false);
            }
            #[cfg(verus_keep_ghost)]
            proof! { assert(sizes.len() <= usize::MAX); }
            (sizes, covered.max(sheets))
        }
        _ if spec.uniform_signatures => uniform_signatures(sheets, capacity),
        _ => {
            let mut sizes = Vec::new();
            append_signatures(&mut sizes, sheets, capacity, spec.balance_signatures);
            (sizes, sheets)
        }
    }
}

/// Uniform signatures deliberately pad the last signature to full capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires sheets > 0, capacity > 0, sheets + capacity - 1 <= usize::MAX,
    ensures
        minimal_groups(sheets, capacity, plan.0.len()),
        forall|i: int| 0 <= i < plan.0.len() ==> #[trigger] plan.0@[i] == capacity,
        plan.1 == plan.0.len() * capacity, sheets <= plan.1 < sheets + capacity,
))]
fn uniform_signatures(sheets: usize, capacity: usize) -> (Vec<usize>, usize) {
    let count = groups_needed(sheets, capacity);
    (vec![capacity; count], count * capacity)
}

/// Build an automatic schedule or complete a short custom schedule in place.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires sheets > 0, capacity > 0,
    ensures schedule(old(sizes)@, final(sizes)@, sheets, capacity, balanced),
))]
fn append_signatures(sizes: &mut Vec<usize>, sheets: usize, capacity: usize, balanced: bool) {
    let groups = groups_needed(sheets, capacity);
    let start = sizes.len();
    sizes.reserve(groups);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start == old(sizes).len(),
            schedule_prefix(old(sizes)@, sizes@, sheets, capacity, groups, balanced),
        decreases groups - (sizes.len() - start),
    ))]
    while sizes.len() - start < groups {
        let index = sizes.len() - start;
        sizes.push(signature_size(sheets, capacity, groups, index, balanced));
    }
}

/// A fixed schedule fills each signature except the last. Balancing shares
/// the remainder among the first signatures, one extra sheet apiece.
#[cfg_attr(verus_keep_ghost, verifier::nonlinear)]
#[cfg_attr(verus_keep_ghost, verus_spec(size =>
    requires
        sheets > 0, capacity > 0, index < groups,
        minimal_groups(sheets, capacity, groups),
    ensures span(sheets, capacity, groups, index as int, balanced, size),
))]
fn signature_size(
    sheets: usize,
    capacity: usize,
    groups: usize,
    index: usize,
    balanced: bool,
) -> usize {
    if balanced {
        let base = sheets / groups;
        base + if index < sheets % groups { 1 } else { 0 }
    } else {
        let remaining = sheets - index * capacity;
        remaining.min(capacity)
    }
}

/// Map a zero-based position within a signature into the requested page sequence.
/// Flyleaves and padding have no source.
#[cfg_attr(verus_keep_ghost, verus_spec(page =>
    requires offset + local <= usize::MAX,
    ensures matches_selection(offset + local, start, count, page),
))]
pub(crate) const fn selected_page(
    offset: usize,
    local: usize,
    start: usize,
    count: usize,
) -> Option<usize> {
    let slot = offset + local;
    if slot < start || slot - start >= count {
        None
    } else {
        Some(slot - start)
    }
}

/// Map a one-based signature position to a one-based source page for the preview.
#[cfg_attr(verus_keep_ghost, verus_spec(shown =>
    requires can_preview(*plan, offset, position),
    ensures displays(*plan, offset, position, shown),
))]
pub(super) fn preview_source_page(
    plan: &SignaturePlan,
    offset: usize,
    position: usize,
) -> Option<usize> {
    let local = position.checked_sub(1)?;
    let logical = selected_page(offset, local, plan.content_start(), plan.logical_pages)?;
    Some(plan.source_page_index(logical) + 1)
}

/// Total pages and the portions reserved at the two ends of a book.
pub(super) struct PageCounts {
    pub(super) total: usize,
    pub(super) front: usize,
    pub(super) back: usize,
}

/// Count both sides of each flyleaf before choosing the minimum sheet count.
#[cfg_attr(verus_keep_ghost, verus_spec(pages =>
    requires logical + 4 * limit <= usize::MAX,
    ensures occupied(logical, front_leaves, back_leaves, limit, pages),
))]
fn pages_with_flyleaves(
    logical: usize,
    front_leaves: usize,
    back_leaves: usize,
    limit: usize,
) -> PageCounts {
    let front = front_leaves.min(limit) * 2;
    let back = back_leaves.min(limit) * 2;
    PageCounts {
        total: front + logical + back,
        front,
        back,
    }
}

/// Round the smaller share down to whole leaves. On a tie the extra
/// leaf goes to the back, along with any unpaired blank verso.
#[cfg_attr(verus_keep_ghost, verifier::nonlinear)]
#[cfg_attr(verus_keep_ghost, verus_spec(pages =>
    requires placed <= padded, front_weight <= 2, back_weight <= 2, front_weight + back_weight > 0,
    ensures
        pages.total + placed == padded,
        distribution(pages.total, front_weight, back_weight, pages),
))]
pub(super) const fn split_blank_pages(
    padded: usize,
    placed: usize,
    front_weight: usize,
    back_weight: usize,
) -> PageCounts {
    let total = padded.saturating_sub(placed);
    let leaves = total / 2;
    let parts = front_weight + back_weight;
    let leading_leaves = if front_weight <= back_weight {
        leaves * front_weight / parts
    } else {
        leaves - leaves * back_weight / parts
    };
    let front = leading_leaves * 2;
    PageCounts {
        total,
        front,
        back: total - front,
    }
}

/// Distribute unused space only after the final signature sizes are known.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires
        ready_to_pack(logical_pages, source_page_indices, pps, occupied, min_sheets, schedule),
    ensures
        packed(plan, placement),
        plan.logical_pages == logical_pages, plan.source_page_indices == source_page_indices,
        plan.front_flyleaf_pages == occupied.front, plan.back_flyleaf_pages == occupied.back,
        plan.pages_per_sheet == pps, plan.minimum_sheets == min_sheets,
        plan.sheets_per_sig == schedule.0, plan.total_sheets == schedule.1,
))]
fn finish_plan(
    logical_pages: usize,
    source_page_indices: Option<Vec<usize>>,
    pps: usize,
    occupied: PageCounts,
    min_sheets: usize,
    schedule: (Vec<usize>, usize),
    placement: BlankPlacement,
) -> SignaturePlan {
    let (sheets_per_sig, total_sheets) = schedule;
    let padded_pages = total_sheets * pps;
    let (front_weight, back_weight) = match placement {
        BlankPlacement::AllAtBack => (0, 1),
        BlankPlacement::MoreInBack => (1, 2),
        BlankPlacement::Split => (1, 1),
        BlankPlacement::MoreInFront => (2, 1),
        BlankPlacement::AllAtFront => (1, 0),
    };
    let padding = split_blank_pages(padded_pages, occupied.total, front_weight, back_weight);
    #[cfg(verus_keep_ghost)]
    proof! {
        recto_and_conservation(logical_pages, occupied, pps, total_sheets, padded_pages,
            front_weight, back_weight, padding);
    }

    SignaturePlan {
        logical_pages,
        source_page_indices,
        padded_pages,
        blank_pages: padding.total,
        pages_per_sheet: pps,
        front_flyleaf_pages: occupied.front,
        back_flyleaf_pages: occupied.back,
        leading_blank_pages: padding.front,
        trailing_blank_pages: padding.back,
        minimum_sheets: min_sheets,
        total_sheets,
        sheets_per_sig,
    }
}

/// Select all signatures or a single one-based reprint. Skipped signatures
/// still contribute to the page offset of the first printed sheet.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    requires offset(sizes@, pps, sizes.len() as int) <= usize::MAX,
    ensures signature_range(sizes@, pps, chosen, window.0.start, window.0.end, window.1),
))]
pub(super) fn signature_window(
    sizes: &[usize],
    pps: usize,
    chosen: Option<usize>,
) -> (std::ops::Range<usize>, usize) {
    let range = match chosen {
        Some(n) if n > 0 && n <= sizes.len() => n - 1..n,
        Some(_) => 0..0,
        None => 0..sizes.len(),
    };
    let mut base = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset(sizes@, pps, sizes.len() as int) <= usize::MAX,
            index <= range.start <= sizes.len(),
            base == offset(sizes@, pps, index as int),
        decreases range.start - index,
    ))]
    while index < range.start {
        #[cfg(verus_keep_ghost)]
        proof! { step_fits(sizes@, pps, index as int); }
        advance_signature(&mut base, sizes[index], pps);
        index += 1;
    }
    (range, base)
}

/// Return a signature's start and page count, then advance to its successor.
#[cfg_attr(verus_keep_ghost, verus_spec(span =>
    requires *old(offset) + sheets * pps <= usize::MAX,
    ensures
        span.0 == *old(offset), span.1 == sheets * pps,
        *final(offset) == span.0 + span.1,
))]
pub(crate) fn advance_signature(offset: &mut usize, sheets: usize, pps: usize) -> (usize, usize) {
    let start = *offset;
    let pages = sheets * pps;
    *offset += pages;
    (start, pages)
}
