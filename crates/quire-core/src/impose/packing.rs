// The optional Verus target checks these functions directly. Their predicates
// and proof boundaries live in verification/packing.rs and verification/README.md.

/// Every plan has at least one sheet and one signature. Round up a partial
/// group without adding to the item count, which could overflow.
#[cfg_attr(verus_keep_ghost, verifier::nonlinear)]
#[cfg_attr(verus_keep_ghost, verus_spec(groups =>
    requires capacity > 0,
    ensures minimal_groups(items, capacity, groups),
))]
pub(super) const fn groups_needed(items: usize, capacity: usize) -> usize {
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
        custom.is_some() ==> prefixes_fit(custom.unwrap()@, limit),
    ensures dispatched(sheets, target, limit, custom, uniform, balanced, result),
))]
pub(super) fn signature_schedule(
    sheets: usize,
    target: usize,
    limit: usize,
    custom: Option<&[usize]>,
    uniform: bool,
    balanced: bool,
) -> (Vec<usize>, usize) {
    let capacity = target.clamp(1, limit);
    match custom {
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
            (sizes, covered.max(sheets))
        }
        _ if uniform => uniform_signatures(sheets, capacity),
        _ => {
            let mut sizes = Vec::new();
            append_signatures(&mut sizes, sheets, capacity, balanced);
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
pub(super) fn pages_with_flyleaves(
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
