/// One parsed 1-based page range entry (`start..=end`, where `end = None` extends to the last page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageRangeSegment {
    pub(crate) start: usize,
    pub(crate) end: Option<usize>,
}

/// The bound that stopped the expansion, with its value for diagnostics.
pub(crate) enum RangeLimit {
    Document(usize),
    Selection(usize),
}

/// Expand the syntax-checked segments in order, retaining repeated pages.
/// The start becomes zero-based and the inclusive end becomes exclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires valid(segments@),
    ensures exact(segments@, total_pages, limit, out),
))]
pub(crate) fn expand_page_range(
    segments: &[PageRangeSegment],
    total_pages: usize,
    limit: usize,
) -> Result<Vec<usize>, RangeLimit> {
    let mut out = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant prefix(segments@, total_pages, limit, iter.index@, out@),
    ))]
    for seg in segments {
        let end = seg.end.unwrap_or(total_pages);
        if seg.start > total_pages || end > total_pages {
            return Err(RangeLimit::Document(total_pages));
        }
        let first = seg.start - 1;
        if end - first > limit - out.len() {
            return Err(RangeLimit::Selection(limit));
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(next =>
            invariant
                out.len() + end - first - next.index@ <= limit,
                bounded(out@, total_pages), end <= total_pages,
                out@ =~= requested(segments@, total_pages, iter.index@) + span(first as int, next.index@),
        ))]
        for page in first..end {
            out.push(page);
        }
    }
    Ok(out)
}
