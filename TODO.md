# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Pending

Known gaps. Each needs a decision or a fix.

- **Smart Typography rule subsets and touching quotes.** When quote marks touch (`'''`, `"'`) or a quote touches a URL, a run with only some rules ticked can give a different result than a run with all rules. A fix changes the all-rules output, so it needs new expected results in `crates/quire-core/src/edit.rs` tests.
- **Hover tips on SVG marks are checked in Chromium only.** The Signatures diagram and sheet preview tips use invisible hit rectangles. Check them in Firefox and Safari.
- **History** Allow user to have undo/redo history with ctrl+Z (open to debate, item manually added to the to-do list)
