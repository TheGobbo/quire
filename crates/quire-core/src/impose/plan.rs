use crate::diagnostics::{PageRangeErrorKind, StructuredWarning};
use crate::model::{
    BlankPlacement, DuplexMode, ImpositionSpec, MAX_FLYLEAVES, MAX_PAGE_RANGE_PAGES,
    MAX_SHEETS_PER_SIGNATURE, SignaturePlan, parse_page_range_segments,
};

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

/// Returns a short lowercase sheet-size tag (e.g. `"a4"`, `"a4-portrait"`, `"a3"`, `"letter"`, or `"250x180mm"`)
/// for accurate PDF download filenames.
pub fn sheet_size_slug(spec: &ImpositionSpec) -> String {
    let w = spec.sheet_width_mm;
    let h = spec.sheet_height_mm;
    let near = |a: f64, b: f64| (a - b).abs() < 0.6;
    if near(w, 297.0) && near(h, 210.0) {
        "a4".into()
    } else if near(w, 210.0) && near(h, 297.0) {
        "a4-portrait".into()
    } else if near(w, 279.4) && near(h, 215.9) {
        "letter".into()
    } else if near(w, 215.9) && near(h, 279.4) {
        "letter-portrait".into()
    } else if near(w, 355.6) && near(h, 215.9) {
        "legal".into()
    } else if near(w, 215.9) && near(h, 355.6) {
        "legal-portrait".into()
    } else if near(w, 420.0) && near(h, 297.0) {
        "a3".into()
    } else if near(w, 297.0) && near(h, 420.0) {
        "a3-portrait".into()
    } else if near(w, 431.8) && near(h, 279.4) {
        "tabloid".into()
    } else if near(w, 279.4) && near(h, 431.8) {
        "tabloid-portrait".into()
    } else {
        format!("{}x{}mm", w.round() as u32, h.round() as u32)
    }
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
) -> Vec<StructuredWarning> {
    let mut warnings = Vec::new();
    if total_pages == 0 {
        return warnings;
    }
    if let Some(raw) = spec.page_range.as_deref().map(str::trim)
        && !raw.is_empty()
        && let Ok(selected_indices) = parse_page_range(raw, total_pages)
    {
        let mut seen = std::collections::HashSet::with_capacity(selected_indices.len());
        let mut duplicates = Vec::new();
        let mut previous = None;
        let mut reordered = false;
        for &idx in &selected_indices {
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
        if seen.len() < total_pages || reordered {
            warnings.push(StructuredWarning::page_range_selection(
                seen.len(),
                total_pages,
                reordered,
            ));
        }
    }
    let plan = plan_signatures_for_document(total_pages, spec);
    if let Some(ref custom) = spec.custom_signatures {
        let requested: usize = custom.iter().sum();
        let min_needed = (plan.front_flyleaf_pages + plan.logical_pages + plan.back_flyleaf_pages)
            .div_ceil(plan.pages_per_sheet)
            .max(1);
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
    }
    warnings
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
    let pps = spec.format.pages_per_sheet();
    let target = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
    let front_flyleaf_pages = spec.front_flyleaves.min(MAX_FLYLEAVES) * 2;
    let back_flyleaf_pages = spec.back_flyleaves.min(MAX_FLYLEAVES) * 2;
    let placed_pages = front_flyleaf_pages + logical_pages + back_flyleaf_pages;
    let min_sheets = placed_pages.div_ceil(pps).max(1);

    let (sheets_per_sig, total_sheets) = match spec.custom_signatures.as_deref() {
        Some(custom) if !custom.is_empty() => {
            let mut v: Vec<usize> = custom
                .iter()
                .map(|&k| k.clamp(1, MAX_SHEETS_PER_SIGNATURE))
                .collect();
            let sum: usize = v.iter().sum();
            if sum < min_sheets {
                let tail = *v.last().unwrap_or(&target);
                let mut rem = min_sheets - sum;
                while rem > 0 {
                    let take = rem.min(tail);
                    v.push(take);
                    rem -= take;
                }
            }
            let total: usize = v.iter().sum();
            (v, total)
        }
        _ => {
            if spec.uniform_signatures {
                let num_sigs = min_sheets.div_ceil(target);
                let total = num_sigs * target;
                (vec![target; num_sigs], total)
            } else {
                let v = if !spec.balance_signatures {
                    let mut v = Vec::new();
                    let mut rem = min_sheets;
                    while rem > 0 {
                        let take = rem.min(target);
                        v.push(take);
                        rem -= take;
                    }
                    v
                } else {
                    let num_sigs = min_sheets.div_ceil(target);
                    let base = min_sheets / num_sigs;
                    let extra = min_sheets % num_sigs;
                    (0..num_sigs)
                        .map(|i| base + usize::from(i < extra))
                        .collect()
                };
                (v, min_sheets)
            }
        }
    };

    let padded_pages = total_sheets * pps;
    let blank_pages = padded_pages.saturating_sub(placed_pages);
    // Leading blanks come in whole leaves, so page 1 always lands on a recto and mirrored
    // inside and outside margins keep their sides. On an odd-page book the one blank page that
    // does not fill a leaf goes to the back, where it becomes the final verso.
    let blank_leaves = blank_pages / 2;
    let leading_blank_pages = match spec.blank_placement {
        BlankPlacement::AllAtBack => 0,
        BlankPlacement::MoreInBack => (blank_leaves / 3) * 2,
        BlankPlacement::Split => (blank_leaves / 2) * 2,
        BlankPlacement::MoreInFront => (blank_leaves * 2).div_ceil(3).min(blank_leaves) * 2,
        BlankPlacement::AllAtFront => blank_leaves * 2,
    };
    let trailing_blank_pages = blank_pages.saturating_sub(leading_blank_pages);

    SignaturePlan {
        logical_pages,
        padded_pages,
        blank_pages,
        pages_per_sheet: pps,
        front_flyleaf_pages,
        back_flyleaf_pages,
        leading_blank_pages,
        trailing_blank_pages,
        total_sheets,
        sheets_per_sig,
    }
}
