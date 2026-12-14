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

/// Uniform signatures deliberately pad the last signature to full capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires sheets > 0, capacity > 0, sheets + capacity - 1 <= usize::MAX,
    ensures
        minimal_groups(sheets, capacity, plan.0.len()),
        forall|i: int| 0 <= i < plan.0.len() ==> #[trigger] plan.0@[i] == capacity,
        plan.1 == plan.0.len() * capacity, sheets <= plan.1 < sheets + capacity,
))]
pub(super) fn uniform_signatures(sheets: usize, capacity: usize) -> (Vec<usize>, usize) {
    let count = groups_needed(sheets, capacity);
    (vec![capacity; count], count * capacity)
}

/// Build an automatic schedule or complete a short custom schedule in place.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires sheets > 0, capacity > 0,
    ensures schedule(old(sizes)@, final(sizes)@, sheets, capacity, balanced),
))]
pub(super) fn append_signatures(
    sizes: &mut Vec<usize>,
    sheets: usize,
    capacity: usize,
    balanced: bool,
) {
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
pub(super) const fn selected_page(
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
