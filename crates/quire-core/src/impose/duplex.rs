use super::{DuplexMode, ImpositionSpec, SignaturePlan};

/// One grid cell on an imposed sheet side (driven by `FoldLayout`).
///
/// `col` runs left-to-right (`0..cols`), `row` runs bottom-to-top (`0` = bottom row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetCell {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub leaf_depth: usize,
    pub page: Option<usize>,
}

impl SheetCell {
    /// Return the reading index, source form index and clockwise quarter turns.
    /// A head-to-head row adds a half turn to the source page's own turn.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires orientation::can_place(*plan, *self),
        ensures orientation::placement(*plan, spec.source_rotation, *self, result),
    ))]
    pub(super) fn print_source(
        &self,
        plan: &SignaturePlan,
        spec: &ImpositionSpec,
    ) -> Option<(usize, usize, i8)> {
        let logical = self.page?;
        let source = plan.source_page_index(logical);
        let turn = spec.source_rotation.quarter_turns_for_page(source + 1);
        let turns = match (self.rotate_180, turn) {
            (false, _) => turn,
            (true, 0) => 2,
            (true, _) => -turn,
        };
        Some((logical, source, turns))
    }
}

/// One physical printed sheet side (Front or Back) carrying all placed page cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSide {
    pub sig_index: usize,
    pub sheet_in_sig: usize,
    pub sheets_in_sig: usize,
    pub is_back: bool,
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<SheetCell>,
}

impl DuplexMode {
    #[cfg_attr(verus_keep_ghost, verus_spec(keep =>
        ensures keep == prints(self, is_back),
    ))]
    pub(super) fn prints_side(self, is_back: bool) -> bool {
        match self {
            Self::FrontsOnly => !is_back,
            Self::BacksOnly => is_back,
            Self::Duplex | Self::ManualDuplex => true,
        }
    }
}

/// Orders interleaved `[F0, B0, F1, B1, ...]` sheet sides according to `DuplexMode`
/// and optional 1-based `signature_index` filter.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    ensures out@ == ordered(all_sides@, duplex_mode, reverse_manual_backs, signature_index),
))]
pub fn order_sides_for_output(
    all_sides: Vec<SheetSide>,
    duplex_mode: DuplexMode,
    reverse_manual_backs: bool,
    signature_index: Option<usize>,
) -> Vec<SheetSide> {
    let filtered = match (signature_index, duplex_mode) {
        (None, DuplexMode::Duplex | DuplexMode::ManualDuplex) => {
            #[cfg(verus_keep_ghost)]
            proof! { all_kept(all_sides@, duplex_mode); }
            all_sides
        }
        _ => {
            let matching = all_sides.into_iter().filter(
                #[cfg_attr(verus_keep_ghost, verus_spec(keep: bool =>
                    ensures keep == included(*side, duplex_mode, signature_index),
                ))]
                |side| {
                    let selected = match signature_index {
                        Some(n) => n.checked_sub(1) == Some(side.sig_index),
                        None => true,
                    };
                    selected && duplex_mode.prints_side(side.is_back)
                },
            );
            let selected = matching.collect();
            #[cfg(verus_keep_ghost)]
            proof! {
                filter_order(all_sides@, filter_keep(matching), duplex_mode, signature_index);
            }
            selected
        }
    };
    match duplex_mode {
        DuplexMode::ManualDuplex => manual_duplex(filtered, reverse_manual_backs),
        DuplexMode::BacksOnly if reverse_manual_backs => {
            let mut backs = filtered;
            backs.reverse();
            backs
        }
        _ => filtered,
    }
}

/// Keep each stack in print order. Only the back stack can reverse on re-feed.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    ensures out@ == manual_order(sides@, reverse_backs),
))]
fn manual_duplex(sides: Vec<SheetSide>, reverse_backs: bool) -> Vec<SheetSide> {
    let mut fronts = Vec::with_capacity(sides.len() / 2);
    let mut backs = Vec::with_capacity(sides.len() / 2);
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant stacks(sides@, iter.index@, fronts@, backs@),
    ))]
    for side in sides {
        #[cfg(verus_keep_ghost)]
        proof! { next_side(sides@, iter.index@); }
        if side.is_back {
            backs.push(side);
        } else {
            fronts.push(side);
        }
    }
    if reverse_backs {
        backs.reverse();
    }
    fronts.append(&mut backs);
    fronts
}
