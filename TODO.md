# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Deferred

Deferred on purpose. Each item says what must happen first.

- **Sextodecimo (16mo, 32 pages per sheet).** Now unblocked by the shared `FoldLayout` table in `crates/quire-core/src/impose.rs` and the engine-driven `preview_imposition` API (`imposeModel.ts` retired). Add the 4×4 16mo `FoldLayout` entry, 3D folding invariant test, and UI format selector; update `WHAT_QUIRE_IS_NOT.md` §7 in the same change.
- **Creep per leaf for Quarto and Octavo.** Now unblocked by `FoldCellTemplate::leaf_depth` in `FoldLayout`. Shift each cell individually by its nested leaf depth instead of shifting all cells of a printed sheet equally, and update the Duplex & Creep preview accordingly.

## Pending

Known gaps. Each needs a decision or a fix.

- **Structure commands stay enabled during an operation.** Auto-Split, Edit Splits, Exclude Boilerplate, Group and Ungroup can be clicked while another operation runs. Compile Book, Impose Sheets and Download PDF are disabled by `busyLabel`, but `busyLabel` is also set on each chapter click, so the same rule makes the Structure buttons flicker. Split `busyLabel` into structural work and preview work first.
- **Smart Typography rule subsets and touching quotes.** When quote marks touch (`'''`, `"'`) or a quote touches a URL, a run with only some rules ticked can give a different result than a run with all rules. A fix changes the all-rules output, so it needs new expected results in `crates/quire-core/src/edit.rs` tests.
- **Text view refresh on long chapters is not verified.** After a Smart Typography or Find & Replace apply, a chapter with more than 80 blocks reloads through `refreshLoadedChapter`. The code is fixed, but no test book has a chapter that long. Add one to the E2E fixtures.
- **Hard-coded English.** Command Palette entry labels, some Settings labels, store toasts and the `Now` / `New` card labels do not use `t()`.
- **Settings memory-profile hints.** The hints are a visible paragraph. Move them to a hover tip. `web/e2e/06-craft-editors.spec.ts` asserts the paragraph text and must change with it.
- **"Volume" still names the physical book in some strings.** The oversize banner now says "Book". The compile-error toast `errors.oversize` and several other `en.json` strings still say "volume". `web/e2e/04-tutorial-spreads-guidance.spec.ts` asserts the toast text.
- **The tour card covers ribbon controls.** On a step that points at a ribbon tab, the card sits under the File tab and covers the left part of the open ribbon. On the Impose step it covers the mark switches.
- **`WHAT_QUIRE_IS_NOT.md` §7 is stale.** It lists PDF as a deferred input format. PDF import ships.
- **Hover tips on SVG marks are checked in Chromium only.** The Signatures diagram and sheet preview tips use invisible hit rectangles. Check them in Firefox and Safari.
