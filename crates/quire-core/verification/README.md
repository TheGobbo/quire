# Verifying the fold tables

Run `make verify-imposition` at the repository root with
[Verus 0.2026.12.13.c2ee748](https://github.com/verus-lang/verus/releases/tag/release/0.2026.12.13.c2ee748)
and the repository's Rust 1.100.1 toolchain. Use the solver bundled with that release.
If the executable is outside `PATH`, pass `VERUS=/path/to/verus` to Make.

This optional target uses `--no-cheating`. Ordinary Cargo, Studio and WASM builds
require no verifier or proof dependencies.

## What the proof checks

[fold.rs](fold.rs) includes the production [cell definitions](../src/impose/fold/cells.rs).
Verus enables each method's specification with `verus_keep_ghost`. The tables and
executable arithmetic have a single definition.

For one complete signature with padding already counted, each side has
`pages_per_sheet / 2` cells. The two halves of the **page sequence** count inward
from opposite ends of the book. Both halves occur on each **printed side**.

- `all_formats` checks both grids in row order and all half-and-offset pairs
  for Folio, Quarto, Octavo and Sextodecimo. No slot is missing or repeated.
- `each_cell_is_valid` establishes the page calculation's preconditions for every
  table cell on every sheet of the signature. The Rust method has to produce an
  in-range page without integer underflow or overflow.
- `every_page` recovers an actual cell index and sheet from a page number.
  `unique_cell` and `unique_page` exclude collisions in either direction.
- The Rust methods for mirrored columns and leaf depth must satisfy their
  bounds and exact reflection and distance formulas.

These claims assume a consistent sheet count and a signature size representable
by `usize`. They do not depend on an example length or a test corpus.

## How to change a format

Change the production tables, update the shape checks in `all_formats`, then
verify again. Check the physical fold separately. A permutation can contain every
page exactly once while putting a heading upside down or two pages out of order.

```sh
make verify-imposition
cargo test -p quire-core --test suite folded_sheet_3d_physical_folding_invariants_all_formats_ltr_and_rtl
```

The Rust test uses the public planner and an independent fold simulation. It
checks both binding directions, every supported signature depth, and additional
jobs with blanks and flyleaves. The proof does not cover format dispatch, the
selection of source pages, the partition into signatures, paper geometry,
rendered ink, PDF serialization or a physical printer's duplex settings.
