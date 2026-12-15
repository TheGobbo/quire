use crate::diagnostics::{PageRangeErrorKind, StructuredWarning};
use crate::model::{
    BlankPlacement, DuplexMode, ImpositionSpec, MAX_FLYLEAVES, MAX_PAGE_RANGE_PAGES,
    MAX_SHEETS_PER_SIGNATURE, PhysicalBook, SignaturePlan, parse_page_range_segments,
};

impl ImpositionSpec {
    /// Physical settings can travel between books. Page numbers and an
    /// exact schedule refer to this particular set of pages in order.
    pub(crate) fn clear_book_selection(&mut self) {
        self.page_range = None;
        self.custom_signatures = None;
    }
}

pub(crate) fn reset_book_selection(book: &mut PhysicalBook) -> Option<StructuredWarning> {
    let notice = StructuredWarning::book_print_selection_reset(book);
    book.imposition.clear_book_selection();
    notice
}

/// Parses a 1-based page range string into ordered 0-based page indices validated against `total_pages`.
pub fn parse_page_range(raw: &str, total_pages: usize) -> Result<Vec<usize>, String> {
    parse_page_range_structured(raw, total_pages).map_err(|w| w.message)
}

/// Parses a 1-based page range string, returning a directly constructed [`StructuredWarning`]
/// on failure so core diagnostics do not re-parse English error text.
pub(crate) fn parse_page_range_structured(
    raw: &str,
    total_pages: usize,
) -> Result<Vec<usize>, Box<StructuredWarning>> {
    let segments = parse_page_range_segments(raw).map_err(|msg| {
        StructuredWarning::page_range_invalid(PageRangeErrorKind::Invalid, None, msg)
    })?;
    let mut out = Vec::new();
    for seg in segments {
        let start = seg.start;
        let end = seg.end.unwrap_or(total_pages);
        if start > total_pages || end > total_pages {
            return Err(Box::new(StructuredWarning::page_range_invalid(
                PageRangeErrorKind::OutOfBounds,
                Some(total_pages),
                format!(
                    "page_range '{raw}' references page(s) past the document's {total_pages} page(s)"
                ),
            )));
        }
        let span = end.saturating_sub(start).saturating_add(1);
        if out.len().saturating_add(span) > MAX_PAGE_RANGE_PAGES {
            return Err(Box::new(StructuredWarning::page_range_invalid(
                PageRangeErrorKind::TooManyPages,
                Some(MAX_PAGE_RANGE_PAGES),
                format!("page_range selects more than {MAX_PAGE_RANGE_PAGES} pages"),
            )));
        }
        for p in start..=end {
            out.push(p - 1);
        }
    }
    Ok(out)
}

impl DuplexMode {
    pub(super) fn prints_side(self, is_back: bool) -> bool {
        match self {
            Self::FrontsOnly => !is_back,
            Self::BacksOnly => is_back,
            Self::Duplex | Self::ManualDuplex => true,
        }
    }

    /// Keep separate print passes distinct on disk, including after extracting signature ZIPs.
    pub const fn filename_suffix(self) -> &'static str {
        match self {
            Self::Duplex => "",
            Self::ManualDuplex => "-manual",
            Self::FrontsOnly => "-fronts",
            Self::BacksOnly => "-backs",
        }
    }
}

/// Paper name, long and short edges in millimetres, and whether sold in inches.
pub const SHEET_PRESETS: &[(&str, f64, f64, bool)] = &[
    ("A4", 297.0, 210.0, false),
    ("Letter", 279.4, 215.9, true),
    ("Legal", 355.6, 215.9, true),
    ("A3", 420.0, 297.0, false),
    ("Tabloid", 431.8, 279.4, true),
];

/// Name only exact presets. Even fractional differences can change trim clearance.
pub fn sheet_size_slug(spec: &ImpositionSpec) -> String {
    let w = spec.sheet_width_mm;
    let h = spec.sheet_height_mm;
    for &(name, long, short, _) in SHEET_PRESETS {
        if (w, h) == (long, short) {
            return name.to_ascii_lowercase();
        }
        if (w, h) == (short, long) {
            return format!("{}-portrait", name.to_ascii_lowercase());
        }
    }
    format!("{w}x{h}mm")
}

/// Computes the number of logical pages that will actually be imposed after applying `spec.page_range`
/// (falling back to `total_pages` when no range is set or if `total_pages == 0`).
pub fn effective_logical_pages(total_pages: usize, spec: &ImpositionSpec) -> usize {
    if total_pages == 0 {
        return 0;
    }
    match spec.page_range.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => parse_page_range(raw, total_pages)
            .map(|sel| sel.len())
            .unwrap_or(total_pages),
        _ => total_pages,
    }
}

/// Computes signature layout for a document of `total_pages`, honoring `spec.page_range` if active.
pub fn plan_signatures_for_document(total_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    plan_signatures_for_spec(effective_logical_pages(total_pages, spec), spec)
}

/// Computes non-fatal structured imposition planning warnings directly at the source.
pub(crate) fn imposition_plan_structured_warnings(
    total_pages: usize,
    spec: &ImpositionSpec,
    plan: &SignaturePlan,
    selection: Option<&[usize]>,
    blank_pages: &[usize],
) -> Vec<StructuredWarning> {
    let mut warnings = Vec::new();
    if total_pages == 0 {
        return warnings;
    }
    if let Some(selected_indices) = selection {
        let mut seen = std::collections::HashSet::with_capacity(selected_indices.len());
        let mut duplicates = Vec::new();
        let mut previous = None;
        let mut reordered = false;
        for &idx in selected_indices {
            if seen.insert(idx) {
                reordered |= previous.is_some_and(|last| idx < last);
                previous = Some(idx);
            } else if duplicates.len() < 4 {
                duplicates.push(idx + 1);
            }
        }
        if !duplicates.is_empty() {
            warnings.push(StructuredWarning::page_range_duplicates(
                selected_indices.len() - seen.len(),
                duplicates,
            ));
        }
        // A saved range can remain valid after a book grows, leaving out
        // every new page. Count distinct pages, not printed copies.
        // Only the typesetter can certify empty source pages. Estimates
        // and imported PDFs have no such evidence.
        let only_blank = !seen.is_empty()
            && seen.len() <= blank_pages.len()
            && seen
                .iter()
                .all(|&idx| blank_pages.binary_search(&(idx + 1)).is_ok());
        if seen.len() < total_pages || reordered || only_blank {
            warnings.push(StructuredWarning::page_range_selection(
                seen.len(),
                total_pages,
                reordered,
                only_blank,
            ));
        }
    }
    if let Some(custom) = spec.custom_signatures.as_deref().filter(|s| !s.is_empty()) {
        let requested: usize = custom.iter().sum();
        let min_needed = plan.minimum_sheets;
        if requested < min_needed {
            warnings.push(StructuredWarning::custom_signatures_short(
                requested, min_needed,
            ));
        } else if requested > min_needed {
            let extra = requested - min_needed;
            warnings.push(StructuredWarning::custom_signatures_extra(
                requested,
                extra,
                extra * plan.pages_per_sheet,
                min_needed,
            ));
        }
    } else if spec.uniform_signatures && plan.total_sheets > plan.minimum_sheets {
        let extra = plan.total_sheets - plan.minimum_sheets;
        warnings.push(StructuredWarning::uniform_signature_padding(
            extra,
            extra * plan.pages_per_sheet,
        ));
    }
    warn_empty_passes(spec, plan, selection, &mut warnings);
    warnings
}

/// A partial pass still needs all its sides for duplex registration. Only
/// signatures at the two edges of the reading pages can put all their content
/// on the other pass. Leave deliberately empty gatherings alone.
fn warn_empty_passes(
    spec: &ImpositionSpec,
    plan: &SignaturePlan,
    selection: Option<&[usize]>,
    warnings: &mut Vec<StructuredWarning>,
) {
    let backs_only = match spec.duplex_mode {
        DuplexMode::FrontsOnly => false,
        DuplexMode::BacksOnly => true,
        DuplexMode::Duplex | DuplexMode::ManualDuplex => return,
    };
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;
    let mut offset = 0;
    for (index, &sheets) in plan.sheets_per_sig.iter().enumerate() {
        let (start, pages) =
            super::packing::advance_signature(&mut offset, sheets, plan.pages_per_sheet);
        let first = content_start.max(start);
        let end = content_end.min(offset);
        if first >= end || end - first == pages {
            continue;
        }
        let signature = index + 1;
        let has_content =
            super::fold::planned_sides(plan, spec.format, spec.page_direction, Some(signature))
                .any(|side| {
                    side.is_back == backs_only && side.cells.iter().any(|c| c.page.is_some())
                });
        if !has_content {
            let logical = first - content_start;
            let source = selection.map_or(logical, |pages| pages[logical]);
            warnings.push(StructuredWarning::empty_signature_pass(
                signature,
                backs_only,
                source + 1,
            ));
        }
    }
}

/// Computes default Folio (2-up) signature layout with optional even balancing to avoid 1-sheet stub signatures; use `plan_signatures_for_spec` for Quarto, Octavo, or Sextodecimo.
pub fn plan_signatures(logical_pages: usize, target_sheets: usize, balance: bool) -> SignaturePlan {
    let spec = ImpositionSpec {
        sheets_per_signature: target_sheets,
        balance_signatures: balance,
        ..Default::default()
    };
    plan_signatures_for_spec(logical_pages, &spec)
}

/// Computes signature layout using full imposition settings (format, custom signatures, blanks, flyleaves).
pub fn plan_signatures_for_spec(logical_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    use super::packing::{
        append_signatures, groups_needed, pages_with_flyleaves, split_blank_pages,
        uniform_signatures,
    };

    let pps = spec.format.pages_per_sheet();
    let target = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
    let occupied = pages_with_flyleaves(
        logical_pages,
        spec.front_flyleaves,
        spec.back_flyleaves,
        MAX_FLYLEAVES,
    );
    let min_sheets = groups_needed(occupied.total, pps);

    let (sheets_per_sig, total_sheets) = match spec.custom_signatures.as_deref() {
        Some(custom) if !custom.is_empty() => {
            let mut sizes: Vec<usize> = custom
                .iter()
                .map(|&k| k.clamp(1, MAX_SHEETS_PER_SIGNATURE))
                .collect();
            let covered: usize = sizes.iter().sum();
            if covered < min_sheets {
                let tail = *sizes.last().unwrap_or(&target);
                append_signatures(&mut sizes, min_sheets - covered, tail, false);
            }
            (sizes, covered.max(min_sheets))
        }
        _ if spec.uniform_signatures => uniform_signatures(min_sheets, target),
        _ => {
            let mut sizes = Vec::new();
            append_signatures(&mut sizes, min_sheets, target, spec.balance_signatures);
            (sizes, min_sheets)
        }
    };

    let padded_pages = total_sheets * pps;
    let (front_weight, back_weight) = match spec.blank_placement {
        BlankPlacement::AllAtBack => (0, 1),
        BlankPlacement::MoreInBack => (1, 2),
        BlankPlacement::Split => (1, 1),
        BlankPlacement::MoreInFront => (2, 1),
        BlankPlacement::AllAtFront => (1, 0),
    };
    let padding = split_blank_pages(padded_pages, occupied.total, front_weight, back_weight);

    SignaturePlan {
        logical_pages,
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
