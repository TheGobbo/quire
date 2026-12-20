/// One parsed 1-based page range entry (`start..=end`, where `end = None` extends to the last page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageRangeSegment {
    pub(crate) start: usize,
    pub(crate) end: Option<usize>,
}

/// A parsed `page_range`: entries to select in order, and entries prefixed with `!` to drop
/// from them.
#[cfg(not(verus_keep_ghost))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedPageRange {
    pub(crate) includes: Vec<PageRangeSegment>,
    pub(crate) excludes: Vec<PageRangeSegment>,
}

/// The bound that stopped the expansion, with its value for diagnostics.
pub(crate) enum RangeLimit {
    Document(usize),
    Selection(usize),
    /// The exclusions removed every selected page.
    #[cfg(not(verus_keep_ghost))]
    Empty,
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

/// Select the pages of a parsed range. Without exclusions this is exactly
/// [`expand_page_range`]. Otherwise every entry must fit the document, an
/// exclusion-only range starts from the whole document, and the merged
/// exclusions are cut out of each entry in order, so repeated pages that
/// survive stay repeated. The cut stops at the first page past `limit`, so
/// the work is bounded by the entry counts and `limit`, not the page counts.
#[cfg(not(verus_keep_ghost))]
pub(crate) fn select_page_range(
    range: &ParsedPageRange,
    total_pages: usize,
    limit: usize,
) -> Result<Vec<usize>, RangeLimit> {
    if range.excludes.is_empty() {
        return expand_page_range(&range.includes, total_pages, limit);
    }
    let whole = [PageRangeSegment {
        start: 1,
        end: None,
    }];
    let includes = if range.includes.is_empty() {
        &whole[..]
    } else {
        &range.includes[..]
    };
    let last = |seg: &PageRangeSegment| seg.end.unwrap_or(total_pages);
    let fits = |seg: &PageRangeSegment| seg.start <= total_pages && last(seg) <= total_pages;
    if !range.excludes.iter().chain(includes).all(fits) {
        return Err(RangeLimit::Document(total_pages));
    }
    let mut cuts: Vec<(usize, usize)> = range.excludes.iter().map(|s| (s.start, last(s))).collect();
    cuts.sort_unstable();
    // Merge overlapping and adjacent cuts, so a page always lies between two of them.
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(cuts.len());
    for (start, end) in cuts {
        match merged.last_mut() {
            Some(prev) if start - 1 <= prev.1 => prev.1 = prev.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut kept = Vec::new();
    let mut count = 0usize;
    for seg in includes {
        let (mut next, end) = (seg.start, last(seg));
        let mut idx = merged.partition_point(|&(_, cut_end)| cut_end < next);
        loop {
            let cut = merged.get(idx).copied().filter(|&(start, _)| start <= end);
            let stop = cut.map_or(end, |(start, _)| start - 1);
            if next <= stop {
                let pages = stop - next + 1;
                if pages > limit - count {
                    return Err(RangeLimit::Selection(limit));
                }
                count += pages;
                kept.push(PageRangeSegment {
                    start: next,
                    end: Some(stop),
                });
            }
            match cut {
                Some((_, cut_end)) if cut_end < end => {
                    next = cut_end + 1;
                    idx += 1;
                }
                _ => break,
            }
        }
    }
    if kept.is_empty() {
        return Err(RangeLimit::Empty);
    }
    expand_page_range(&kept, total_pages, limit)
}
