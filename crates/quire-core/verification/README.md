# Verifying page selection, signature packing and folding

Run `make verify-imposition` at the repository root with
[Verus 0.2026.12.13.c2ee748](https://github.com/verus-lang/verus/releases/tag/release/0.2026.12.13.c2ee748)
and the repository's Rust 1.100.1 toolchain. Use the solver bundled with that release.
If the executable is outside `PATH`, pass `VERUS=/path/to/verus` to Make.

The optional [driver](imposition.rs) uses `--no-cheating`. It includes the
production Rust arithmetic and tables. Verus enables the specifications with `verus_keep_ghost`.
Only the driver enables `proc_macro_hygiene` for the loop invariants. Cargo, Studio
and WASM builds require no verifier or proof dependencies.

## Page selection

[page_range.rs](page_range.rs) checks the [range expansion](../src/model/page_range.rs)
that supplies source indices to the planner and renderer. The proof starts after
syntax validation. It assumes a positive start for each segment and an inclusive
end at or after that start, or an open end. A range with `!` entries reaches the
expansion through `select_page_range`, which cuts the excluded pages out of each
entry first and passes on only closed entries inside the document. The proof
covers that expansion, not the cut.

- On success, the Rust vector equals the concatenation of the requested ranges
  in order. Open ranges reach the last page. Every index is zero-based and
  within the document. `occurrence` and `ordered_occurrences` show that a
  later segment puts its copy of a page after all earlier selections.
- The vector stays within the supplied selection limit. On failure, the result
  identifies the first bound exceeded and its value. The document bound takes
  precedence over the selection limit within a single segment.

The Rust tests exercise the string parser, the selection limit used by Quire
and the warning returned for each failure.

## Sheets and signatures

[packing.rs](packing.rs) checks the Rust [planner](../src/impose/packing.rs)
with the production [ImpositionSpec](../src/model/imposition.rs). `plan_pages`
counts every occurrence in the supplied selection, or uses the source page
count when there is no selection. The plan retains that exact mapping.
The proof checks the format, flyleaves, minimum sheet count, signature
schedule and blank placement against the settings.

The group and schedule proofs cover any positive group size.

- `groups_needed` computes the smallest positive number of groups that can hold
  the items. The planner uses it for pages per sheet and sheets per signature.
  An empty job still gets one sheet. A nonempty job leaves less than one group
  unused.
- `append_signatures` preserves any existing custom entries. Its loop checks
  every new entry in the Rust vector against the expected span of sheets.
  Each signature has at least one sheet and respects the limit. Fixed schedules
  fill every new signature except possibly the last. Balanced sizes differ by
  at most one sheet, with larger signatures first.
- `covers_book` proves by induction that the new entries add exactly the
  requested sheets. `one_booklet` checks that using the minimum sheet count
  as the target gives a single signature for a nonempty job.
- `uniform_signatures` fills every signature to capacity and returns the
  corresponding total. It requires room in `usize` for up to one signature
  less one sheet of padding.
- `signature_schedule` clamps the target and custom sizes to the supplied
  limit. A nonempty custom list takes precedence and retains excess sheets.
  A short list continues at its last clamped size, with only the final
  added signature allowed to be smaller. When no custom sizes are supplied,
  requesting uniform signatures overrides the balance setting.
- `schedule_total` proves that the returned count equals the sum of the
  actual vector, with each size between one and the limit. `planned_capacity`
  shows that the page offset after the last signature equals the padded
  page count and covers all occupied pages.

`plan_pages` requires room in `usize` for the logical pages, maximum
flyleaves and one full signature of padding. The largest possible custom
schedule must also fit. `document_fits` proves both bounds for every
successful range expansion at Quire's selection limit and every full book
within the preview limit, given at most `MAX_CUSTOM_SIGNATURES` entries.
A selection can come from a larger book. `schedule_fits` and
`ready_after_schedule` check all intermediate counts and the padded total.

## Flyleaves and blank placement

`pages_with_flyleaves` caps each end at the supplied leaf limit and counts two
pages per leaf. It assumes room for the logical pages and the maximum flyleaves
at both ends. Given enough padded pages, `split_blank_pages` allocates the
remaining space using front and back weights.

- `recto_and_conservation` shows that flyleaves, reading pages and padding add
  up to the padded total. With an even number of pages per sheet, page one
  starts on a recto and an unmatched blank verso stays at the back.
- `placements` checks all five weight pairs and the order of their leading
  blank counts. Reversing the two-to-one split exchanges whole blank leaves.
  An odd blank page remains at the back in both directions.
- `ready_after_schedule` connects the occupied pages and schedule to the
  Rust `finish_plan` constructor. The constructor checks all five
  `BlankPlacement` choices against the expected number of leading leaves.
  It preserves the sheet vector, the selected source indices and both
  flyleaf counts. The padded count equals the offset after the last signature.

[signature.rs](signature.rs) checks the two lookups on the actual
[SignaturePlan](../src/model/imposition/signature.rs). `content_start` puts
the first reading page after the front flyleaves and leading blanks.
`source_page_index` returns the selected occurrence's source index, or the
logical index itself when no range was supplied.

## Fold tables and page addresses

[layout.rs](layout.rs) checks that each [format](../src/model/binding.rs)
selects its own [Rust layout](../src/impose/fold/layout.rs). The front and
back arrays, grid dimensions, page count and number of spine fold layers
must agree with the format. `side_templates` selects the requested face and
`side_cells` passes the binding direction to the cell builder.

[fold.rs](fold.rs) checks the [cell definitions](../src/impose/fold/cells.rs).
For one complete signature with padding already counted, each side has
`pages_per_sheet / 2` cells. The two halves of the **page sequence** count inward
from opposite ends of the signature. Both halves occur on each **printed side**.

- `all_formats` checks both grids in row order and all half-and-offset pairs
  for Folio, Quarto, Octavo and Sextodecimo. No slot is missing or repeated.
- `each_cell_is_valid` establishes the page calculation's preconditions for every
  table cell on every sheet of the signature. The Rust method has to produce an
  in-range page without integer underflow or overflow.
- `every_page` recovers an actual cell index and sheet from a page number.
  `unique_cell` and `unique_page` exclude collisions in either direction.
- The Rust methods for mirrored columns and leaf depth must satisfy their
  bounds and exact reflection and distance formulas.

## Physical reading order

[physical.rs](physical.rs) tracks one face from its printed grid position,
side and rotation. Each fold halves the longer grid dimension. On a square
grid the top half folds behind the bottom. A vertical fold moves the left
half behind the right for left binding and vice versa for right binding.
The moving stack reverses and its faces turn about the fold axis.

`all_formats` evaluates this model on the eight Rust arrays in both directions
with `compute_only`. Only after folding does it compare each face's rank with
its assigned half and offset. It also checks that the text reads upright.
`nested_position` proves the final page position and orientation for arbitrary
signature depths. Nesting places the first halves of the folded sheets in
outer-to-inner order, followed by the second halves in inner-to-outer order.

The model views the back through the front after a turn about the vertical
axis. The [orientation proof](orientation.rs) connects that convention to
the flip edge and the cells of each print pass.

## Reading pages and reprints

`signature_window` selects every signature or a one-based reprint. An invalid
request yields an empty range. The loop sums the page spans before the first
selected signature using the same `advance_signature` step as full output.
`step_fits` proves that each step fits if the book's total fits.
`reprint_matches_book` ties a selected position to its place in the full book.

The packing proof also checks `selected_page`. Given a signature's offset and
a position inside it, the function returns the zero-based reading index or
`None` for a flyleaf or padding. For any schedule with a consistent, representable
total large enough for the leading blanks and content, `every_page` and
`page_order` prove that each reading index has a unique position in reading order.

[`selected_occurrence`](reading.rs) connects a successful range expansion to
that mapping and the fold model. Given a packed plan for the selection and a
matching format, each requested occurrence has a signature, sheet and table
cell. Its folded position is upright. The one-based label returned by the
Rust `preview_source_page` and the zero-based source index used for print
both name the requested page, including repeated selections. This describes
the complete book before a reprint or duplex pass filters its sides.

`document_ready` takes a successful expansion or a full book, the resulting
plan and the layout for the chosen format. It proves the source bounds and
agreement on pages per sheet. `ordered_copies` applies `selected_occurrence`
to two segments. The earlier selection precedes the later one in the folded
book, even when they request the same page in different signatures.

## From table entries to sheet cells

[assembly.rs](assembly.rs) checks the [Rust cell builder](../src/impose/fold/assembly.rs)
used for preview and print. `either_side` proves that both arrays of a checked
layout meet the builder's preconditions for every sheet of a complete signature
when its end offset fits in `usize`.

The returned vector has one cell per table entry in row order. `printed_position`
locates each entry in that vector, at the original column for left binding
or the reflected one for right binding. The row, rotation and leaf depth agree
with the template. `selected_occurrence` applies this result to the matching
front or back vector. At the same grid position the preview cell holds the
zero-based signature position and the print cell holds the index into the
expanded selection. Flyleaves and padding keep their preview positions and
print blank.

## Paired sides of a signature

[pairing.rs](pairing.rs) checks the [lazy Rust iterator](../src/impose/fold/pairing.rs)
for one signature. `signature_window` establishes the starting page offset
for the job or reprint. `signature_sides` advances it to the next boundary
once, then uses the original offset for both faces of every sheet.

The iterator has two positions per sheet, front then back. The proof checks
the signature and sheet indices, sheet count, dimensions and placed cells
of every side the caller requests. This includes preflight callers that stop
early. `selected_occurrence` identifies the position in this iterator that
carries each requested copy of a page.

`printed_cell` works in the opposite direction. Starting at any cell the
iterator produced, it recovers a position in the signature. Given a selected
range within the document or a full book, source lookup at a reading cell
stays in bounds and agrees with the preview. A cell outside the reading
interval has no source, even in a signature filled entirely by blanks.

## Duplex output

[duplex.rs](duplex.rs) checks the [print pass ordering](../src/impose/duplex.rs)
on any vector of sheet sides, including their complete cell contents. A one-based
signature filter keeps only sides from that signature. Automatic duplex preserves
their order. Manual duplex places every front first, followed by every back.
Separate passes keep just their own side. Only the manual and backs-only passes
can reverse the back stack. The proof preserves repeated inputs and makes no
assumption that the input already has matched pairs.

## From signatures to the print job

[output.rs](output.rs) checks the [Rust collection loops](../src/impose/fold/output.rs)
used by `build_sheet_sides` and by the renderer's `sides_for_print`.
`plan_ready` derives the required counts from the planner. The inner loop
consumes every face of one signature, including entirely blank sides.
`joined` proves that each signature occupies its own contiguous slice,
with two sides per sheet. A reprint starts at the beginning of its output
vector and keeps the original book offset for every cell.

The renderer orders passes once across the selected signatures.
`emitted` traces any side in that ordered vector back to its signature.
[`rendered_cell`](reading.rs) then checks source and preview agreement for
every surviving cell, including reversed backs, repeated pages and blanks.

## Page and sheet orientation

[orientation.rs](orientation.rs) checks the [source and flip settings](../src/model/imposition.rs)
and the [print cell lookup](../src/impose/duplex.rs) used by the PDF writer.
The checks cover every cell in `rendered_cell`, including reprints and reversed backs.

- `SheetCell::print_source` skips blanks. It resolves a reading index to its
  original PDF page before applying odd/even rotation. The final quarter
  turns compose that source turn with the row's half turn. They swap width
  and height exactly when the source setting requires it.
- `FlipEdge::turn_side` decides whether to rotate the entire side. Given the
  sheet's portrait flag, `compensated` first applies the PDF correction and
  then models a flip about the chosen edge. The resulting cell coordinates
  and axes after folding agree with the physical model for both bindings.

## Proof boundaries

Outside the bounds established above, callers must supply representable
sizes and consistent inputs. The Rust suite checks page-range string parsing,
the removal of `!` entries, the [callers](../src/impose/plan.rs) passing the expanded indices to
`plan_pages`, the lazy [preflight traversal](../src/impose/fold.rs) and
the [renderer](../src/impose/render.rs) using the ordered sides to paint
source forms into exported PDFs. Those calls, allocation failures, physical
dimensions (including the portrait comparison), PDF matrices, rendered ink,
serialization and actual printer or manual feeding behaviour remain outside
the proofs. Rust tests follow the source markers and read both the side and
cell matrices from the exported PDF.

## How to change a format

Change the production tables and update `dimensions`, `tables` and the
fold checks in `all_formats`. Confirm that the fold sequence matches the
intended paper folds, then run both the proof and the public planner simulation.

```sh
make verify-imposition
cargo test -p quire-core --lib --test suite -- impose::tests imposition_and_calibration
```

The Rust suite exercises the public planner and an independent fold simulation
for both binding directions, every supported signature depth, and additional
jobs with blanks and flyleaves. It compares each signature reprint with the
corresponding sides in full output for every duplex mode and both back-stack
settings. It also checks the preview's source pages.
