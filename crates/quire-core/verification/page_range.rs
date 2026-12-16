//! Exact expansion of one-based page ranges after syntax validation.

#[vstd::prelude::verus_verify]
pub(crate) mod selection {
    use vstd::prelude::*;
    include!("../src/model/page_range.rs");
    verus! {
        // Each segment starts at one or above. Its own end cannot precede its start.
        pub(crate) open spec fn valid(segments: Seq<PageRangeSegment>) -> bool {
            forall|i: int| 0 <= i < segments.len() ==> {
                let seg = #[trigger] segments[i];
                &&& 1 <= seg.start
                &&& seg.end.is_some() ==> seg.start <= seg.end.unwrap()
            }
        }

        pub(crate) open spec fn last(seg: PageRangeSegment, total: usize) -> int {
            match seg.end {
                Some(page) => page as int,
                None => total as int,
            }
        }

        pub(crate) open spec fn span(first: int, count: int) -> Seq<usize> {
            Seq::new(count as nat, |j: int| (first + j) as usize)
        }

        // Concatenate the first i inclusive segments without sorting or deduplication.
        pub(crate) open spec fn requested(
            segments: Seq<PageRangeSegment>, total: usize, i: int,
        ) -> Seq<usize>
            decreases i,
        {
            if i <= 0 {
                Seq::empty()
            } else {
                let seg = segments[i - 1];
                requested(segments, total, i - 1)
                    + span(seg.start - 1, last(seg, total) + 1 - seg.start)
            }
        }

        pub(crate) open spec fn bounded(pages: Seq<usize>, total: usize) -> bool {
            forall|j: int| 0 <= j < pages.len() ==> #[trigger] pages[j] < total
        }

        pub(crate) open spec fn fits(segment: PageRangeSegment, total: usize) -> bool {
            segment.start <= total && last(segment, total) <= total
        }

        // Every segment in this prefix must fit the document and the running cap.
        pub(crate) open spec fn accepted(
            segments: Seq<PageRangeSegment>, total: usize, limit: usize, i: int,
        ) -> bool {
            &&& 0 <= i <= segments.len()
            &&& forall|j: int| 0 <= j < i ==> {
                &&& fits(#[trigger] segments[j], total)
                &&& requested(segments, total, j + 1).len() <= limit
            }
        }

        pub(crate) open spec fn prefix(
            segments: Seq<PageRangeSegment>, total: usize, limit: usize, i: int, pages: Seq<usize>,
        ) -> bool {
            &&& valid(segments)
            &&& accepted(segments, total, limit, i)
            &&& pages.len() <= limit
            &&& pages =~= requested(segments, total, i)
            &&& bounded(pages, total)
        }

        pub(crate) open spec fn exact(
            segments: Seq<PageRangeSegment>, total: usize, limit: usize,
            result: Result<Vec<usize>, RangeLimit>,
        ) -> bool {
            match result {
                Ok(pages) => prefix(segments, total, limit, segments.len() as int, pages@),
                // A document error wins over the size check within the first failing segment.
                Err(kind) => exists|i: int| {
                    &&& accepted(segments, total, limit, i)
                    &&& i < segments.len()
                    &&& if !fits(#[trigger] segments[i], total) {
                        kind == RangeLimit::Document(total)
                    } else {
                        &&& requested(segments, total, i + 1).len() > limit
                        &&& kind == RangeLimit::Selection(limit)
                    }
                },
            }
        }

        pub(crate) open spec fn position(
            segments: Seq<PageRangeSegment>, total: usize, i: int, p: int,
        ) -> int {
            requested(segments, total, i).len() + p - segments[i].start
        }

        // Page p from segment i retains its position in every longer prefix.
        pub(crate) proof fn occurrence(
            segments: Seq<PageRangeSegment>, total: usize, n: int, i: int, p: int,
        )
            requires
                valid(segments), 0 <= i < n <= segments.len(),
                segments[i].start <= p <= last(segments[i], total),
            ensures ({
                let k = position(segments, total, i, p);
                let pages = requested(segments, total, n);
                0 <= k < pages.len() && pages[k] + 1 == p
            }),
            decreases n - i,
        {
            if i + 1 < n {
                occurrence(segments, total, n - 1, i, p);
            }
        }

        // A later segment always selects a later position, even when p == q.
        pub(crate) proof fn ordered_occurrences(
            segments: Seq<PageRangeSegment>, total: usize, i: int, p: int, j: int, q: int,
        )
            requires
                valid(segments), 0 <= i < j < segments.len(),
                segments[i].start <= p <= last(segments[i], total),
                segments[j].start <= q <= last(segments[j], total),
            ensures position(segments, total, i, p) < position(segments, total, j, q),
        {
            occurrence(segments, total, j, i, p);
        }
    }
}
