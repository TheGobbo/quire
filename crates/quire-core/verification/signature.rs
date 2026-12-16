//! Reading offsets and the source page at each logical occurrence.
use vstd::prelude::*;

include!("../src/model/imposition/signature.rs");

verus! {
    pub(crate) open spec fn first_page(plan: SignaturePlan) -> int {
        plan.front_flyleaf_pages + plan.leading_blank_pages
    }

    pub(crate) open spec fn indexed(plan: SignaturePlan) -> bool {
        plan.source_page_indices.is_some() ==> plan.source_page_indices.unwrap().len() == plan.logical_pages
    }

    pub(crate) open spec fn resolves(plan: SignaturePlan, logical: usize, source: usize) -> bool {
        &&& logical < plan.logical_pages
        &&& match plan.source_page_indices {
            Some(pages) => logical < pages.len() && source == pages@[logical as int],
            None => source == logical,
        }
    }
}
