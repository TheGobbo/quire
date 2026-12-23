use super::packing::plan_pages;
use crate::diagnostics::{PageRangeErrorKind, StructuredWarning, WarningDetail};
use crate::error::{RangeUnit, RangeViolation, SpecError};
use crate::model::{
    DuplexMode, ImpositionSpec, MAX_PAGE_RANGE_PAGES, ParsedPageRange, PhysicalBook, RangeLimit,
    SignaturePlan, parse_page_range_segments, select_page_range,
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

pub(crate) fn checked_page_range(
    range: &ParsedPageRange,
    total_pages: Option<usize>,
) -> Result<Vec<usize>, SpecError> {
    // Before typesetting, the highest requested page is a lower bound. Extending
    // the book can only add pages to open ranges, never rescue an excessive draft.
    let highest = || {
        range
            .includes
            .iter()
            .chain(&range.excludes)
            .map(|s| s.end.unwrap_or(s.start))
            .max()
            .unwrap_or_default()
    };
    let select = |total| select_page_range(range, total, MAX_PAGE_RANGE_PAGES);
    let selected = match total_pages {
        Some(total) => select(total),
        None => {
            let probe = highest();
            // `!1` leaves nothing of a one-page book. One more page shows whether an
            // open entry keeps a page as the book grows, or the exclusions cover all.
            let open = range.includes.is_empty() || range.includes.iter().any(|s| s.end.is_none());
            match select(probe) {
                Err(RangeLimit::Empty) if open && probe < usize::MAX => select(probe + 1),
                selected => selected,
            }
        }
    };
    selected.map_err(|bound| match bound {
        RangeLimit::Document(total) => SpecError::Range(RangeViolation {
            field: "page_range".into(),
            min: 1.0,
            max: total as f64,
            unit: Some(RangeUnit::Pages),
            got: highest() as f64,
        }),
        RangeLimit::Selection(limit) => SpecError::TooManySelectedPages(limit),
        RangeLimit::Empty => SpecError::EmptyPageRange,
    })
}

pub(crate) fn parse_page_range_structured(
    raw: &str,
    total_pages: usize,
) -> Result<Vec<usize>, Box<StructuredWarning>> {
    let range = parse_page_range_segments(raw).map_err(|msg| {
        StructuredWarning::page_range_invalid(PageRangeErrorKind::Invalid, None, msg)
    })?;
    checked_page_range(&range, Some(total_pages)).map_err(|err| {
        Box::new(match err {
            SpecError::Range(_) => StructuredWarning::page_range_invalid(
                PageRangeErrorKind::OutOfBounds,
                Some(total_pages),
                format!(
                    "page_range '{raw}' references page(s) past the document's {total_pages} page(s)"
                ),
            ),
            SpecError::TooManySelectedPages(limit) => StructuredWarning::page_range_invalid(
                PageRangeErrorKind::TooManyPages,
                Some(limit),
                err.to_string(),
            ),
            SpecError::EmptyPageRange => StructuredWarning::page_range_invalid(
                PageRangeErrorKind::Empty,
                None,
                format!("page_range '{raw}' excludes every selected page"),
            ),
            _ => StructuredWarning::page_range_invalid(
                PageRangeErrorKind::Invalid,
                None,
                err.to_string(),
            ),
        })
    })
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

fn source_page_indices(
    total_pages: usize,
    spec: &ImpositionSpec,
) -> Result<Option<Vec<usize>>, Box<StructuredWarning>> {
    spec.page_range
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .map(|raw| parse_page_range_structured(raw, total_pages))
        .transpose()
}

/// An invalid range leaves the whole book available for inspection.
pub fn effective_logical_pages(total_pages: usize, spec: &ImpositionSpec) -> usize {
    source_page_indices(total_pages, spec)
        .ok()
        .flatten()
        .map_or(total_pages, |pages| pages.len())
}

/// An invalid saved range must never expand to the full book at print time.
pub(super) fn checked_signature_plan(
    total_pages: usize,
    spec: &ImpositionSpec,
) -> Result<SignaturePlan, Box<StructuredWarning>> {
    let pages = source_page_indices(total_pages, spec)?;
    Ok(plan_pages(total_pages, pages, spec))
}

/// A preview can fall back to the whole book. Preflight reports the rejected range.
pub fn plan_signatures_for_document(total_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    checked_signature_plan(total_pages, spec)
        .unwrap_or_else(|_| plan_signatures_for_spec(total_pages, spec))
}

/// Computes non-fatal structured imposition planning warnings directly at the source.
pub(crate) fn imposition_plan_structured_warnings(
    total_pages: usize,
    spec: &ImpositionSpec,
    plan: &SignaturePlan,
    blank_pages: &[usize],
) -> Vec<StructuredWarning> {
    let mut warnings = Vec::new();
    if total_pages == 0 {
        return warnings;
    }
    if !spec.printer_checked {
        warnings.push(StructuredWarning::from(WarningDetail::PrinterNotChecked));
    }
    let blank_pages: std::collections::HashSet<_> = blank_pages.iter().copied().collect();
    let mut only_blank = false;
    if let Some(selected_indices) = plan.source_page_indices.as_deref() {
        let mut seen = std::collections::HashSet::with_capacity(selected_indices.len());
        let mut duplicates = Vec::new();
        let mut previous = None;
        let mut reordered = false;
        for &idx in selected_indices {
            if seen.insert(idx) {
                reordered |= previous.is_some_and(|last| idx < last);
                previous = Some(idx);
            } else if duplicates.len() < 4 && !duplicates.contains(&(idx + 1)) {
                duplicates.push(idx + 1);
            }
        }
        if !duplicates.is_empty() {
            warnings.push(StructuredWarning::from(
                WarningDetail::PageRangeDuplicates {
                    duplicate_count: selected_indices.len() - seen.len(),
                    sample_pages: duplicates,
                },
            ));
        }
        // A saved range can remain valid after a book grows, leaving out
        // every new page. Count distinct pages, not printed copies.
        // Only the typesetter can certify empty source pages. Estimates
        // and imported PDFs have no such evidence.
        only_blank = !seen.is_empty()
            && seen.len() <= blank_pages.len()
            && seen.iter().all(|idx| blank_pages.contains(&(idx + 1)));
        if seen.len() < total_pages || reordered || only_blank {
            warnings.push(StructuredWarning::from(WarningDetail::PageRangeSelection {
                selected_pages: seen.len(),
                total_pages,
                reordered,
                only_blank,
            }));
        }
    } else if let Err(warning) = source_page_indices(total_pages, spec) {
        warnings.push(*warning);
    }
    if let Some(custom) = spec.custom_signatures.as_deref().filter(|s| !s.is_empty()) {
        let requested: usize = custom.iter().sum();
        let min_needed = plan.minimum_sheets;
        if requested < min_needed {
            warnings.push(StructuredWarning::from(
                WarningDetail::CustomSignaturesShort {
                    requested_sheets: requested,
                    needed_sheets: min_needed,
                },
            ));
        } else if requested > min_needed {
            let extra = requested - min_needed;
            warnings.push(StructuredWarning::from(
                WarningDetail::CustomSignaturesExtra {
                    requested_sheets: requested,
                    extra_sheets: extra,
                    extra_blank_pages: extra * plan.pages_per_sheet,
                    needed_sheets: min_needed,
                },
            ));
        }
    } else if spec.uniform_signatures && plan.total_sheets > plan.minimum_sheets {
        let extra = plan.total_sheets - plan.minimum_sheets;
        warnings.push(StructuredWarning::from(
            WarningDetail::UniformSignaturePadding {
                extra_sheets: extra,
                extra_blank_pages: extra * plan.pages_per_sheet,
            },
        ));
    }
    if !only_blank {
        warn_empty_signatures(spec, plan, &blank_pages, &mut warnings);
    }
    warnings
}

/// Count actual book content on each pass. A blank leaf or a recto spacer
/// can occupy a cell without carrying any content. Pure padding is deliberate.
fn warn_empty_signatures(
    spec: &ImpositionSpec,
    plan: &SignaturePlan,
    blank_pages: &std::collections::HashSet<usize>,
    warnings: &mut Vec<StructuredWarning>,
) {
    let single_pass = match spec.duplex_mode {
        DuplexMode::FrontsOnly => Some(false),
        DuplexMode::BacksOnly => Some(true),
        DuplexMode::Duplex | DuplexMode::ManualDuplex if blank_pages.is_empty() => return,
        DuplexMode::Duplex | DuplexMode::ManualDuplex => None,
    };
    let ink_page = |logical: usize| {
        let source = plan.source_page_index(logical) + 1;
        (!blank_pages.contains(&source)).then_some(source)
    };
    let mut blank = Vec::new();
    let mut empty_passes = Vec::new();
    let mut anchor = None;
    let content_start = plan.content_start();
    let content_end = content_start + plan.logical_pages;
    let mut offset = 0;
    for (index, &sheets) in plan.sheets_per_sig.iter().enumerate() {
        let (start, pages) =
            super::packing::advance_signature(&mut offset, sheets, plan.pages_per_sheet);
        let first = content_start.max(start);
        let end = content_end.min(offset);
        if first >= end || (end - first == pages && blank_pages.is_empty()) {
            continue;
        }
        let Some(page) = (first..end).find_map(|slot| ink_page(slot - content_start)) else {
            blank.push(index + 1);
            continue;
        };
        let Some(backs_only) = single_pass else {
            continue;
        };
        // The fold templates put each slot on the same side in both
        // reading directions. Reuse the running offset for each signature.
        let templates = spec.format.layout().side_templates(backs_only);
        let has_ink = (0..sheets).any(|sheet| {
            templates.iter().any(|cell| {
                let local = cell.sig_page(pages, plan.pages_per_sheet, sheet);
                super::packing::selected_page(start, local, content_start, plan.logical_pages)
                    .and_then(ink_page)
                    .is_some()
            })
        });
        if !has_ink {
            empty_passes.push(index + 1);
            anchor = Some(page);
        }
    }
    if !blank.is_empty() {
        warnings.push(StructuredWarning::from(
            WarningDetail::BlankSignatureSelection { signatures: blank },
        ));
    }
    if let (Some(backs_only), Some((&first, additional))) =
        (single_pass, empty_passes.split_first())
    {
        let notice = StructuredWarning::from(WarningDetail::EmptySignaturePass {
            signature: first,
            backs_only,
            additional_signatures: additional.to_vec(),
        });
        warnings.push(if additional.is_empty() {
            notice.on_page(anchor)
        } else {
            notice
        });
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
    plan_pages(logical_pages, None, spec)
}
