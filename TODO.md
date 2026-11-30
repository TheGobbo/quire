# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Bugs & Issues

Priority fixes and verified defects, ordered by severity.

### High

- **No dirty-change guards in dialogs, and inconsistent keep-vs-discard exits.** In `typeset-craft-dialog`, `impose-options-dialog`, and `signatures-dialog`, X / Close / `Tab`+Escape / `Enter`+Escape keep edited numeric values while a backdrop click or focused Escape silently discards them. Apply/Save text-field dialogs (Page Design subtitle on "Done"/X/Escape, Images caption on Close/Escape, custom signatures, Assets craft ID, Rename, Group, Auto Split, Explicit Splits) silently drop unsaved input on every exit with no prompt.
- **Top bar ribbon tabs overlap controls and steal clicks at narrow widths.** At `760x700` across both runtimes and locales, ribbon tabs cover `toggle-left-pane`, `btn-undo`, `btn-redo`, and (Native pt-BR) `btn-close-book-home` so clicking Undo or the nav toggle switches ribbon tabs instead, while `btn-settings` clips past the right viewport edge. At `1024x768` Native pt-BR, `btn-redo` overlaps `ribbon-tab-file` by 2 px and the book title truncates to a few characters. Extend `web/e2e/13-ribbon-layout.spec.ts` to cover narrow viewports.

### Medium

- **Unauthenticated LAN peer can exhaust all 32 connection slots and lock out the host.** In `quire serve --lan --token <random>`, the global 32-connection cap (`crates/quire-cli/src/http/mod.rs`) runs at accept time before auth, so 32 half-open LAN requests without a token return `503` to the host's own loopback `/studio` and `/mcp` until the 10 s header deadline expires.
- **EPUB import has no word or node budget ceiling.** A 168 KB EPUB with ~40 MB of short `<p>` elements passes the 64 MiB per-entry cap, consumes ~1.8 GB RSS and 17 to 72 s on import (blocking its session), and is only rejected later at `compile_book`.
- **MCP type and shape errors omit field names and leak Rust internals.** `parse_args` (`mcp.rs`) returns generic serde errors without field paths for most schema-invalid inputs (e.g., `invalid type: floating point 1.5, expected usize`, `missing field mode`, `expected struct ImageSpecPatch with 7 elements`) and prints 300-digit floats on out-of-range numbers.
- **Hard-coded English unit suffixes, `aria-label`s, and internal enum values in pt-BR UI.** `TypesetTab.tsx` and `ImpositionTab.tsx` hard-code `In`, `Out`, `Top`, `Bot`, `ld`, `W`, `H` (and `SplitDialogs.tsx` `pp`); `QNumberInput.tsx` hard-codes `Increase ...` / `Decrease ...` stepper `aria-label`s; `QOverlays.tsx` hard-codes `Dismiss dialog`; Text view header (`edit.chapterMeta`) renders raw `chapter` kind and Book Options chip (`bookOpt.chipToc`) renders raw lowercase `classic`.
- **Untranslated English core and server error messages in pt-BR UI.** Semantic `.quire` errors (`Duplicate node_id ...`, `Unknown node_id ...`, `Trim width must be between ...`), EPUB import detail tails, and Native init `HTTP 503` (`close an unused session with DELETE /mcp...`) surface raw English developer text in pt-BR, and semantic `.quire` errors skip the translated "Couldn't open this .quire file" framing.
- **Warning counts and DPI threshold copy disagree across UI surfaces.** The status bar includes image DPI items in `"3 warnings"` while Inspector's `"Warnings (0)"` tab says `"No warnings"` (listing them under `"Image DPI (3)"`). A 150 DPI image is described with conflicting thresholds across Inspector (`300 DPI recommended`), Illustrations (`150-199 DPI; 200+ DPI recommended`, plus two different borderline strings), and Reading PDF preflight (`Low DPI`).
- **Guided Tour card covers live previews in Book Options, Impose Options, and Illustrations.** On steps 4 to 6 (`1366x768` and `1024x768`), the bottom-right tour card overlaps `[data-agent-watch]` previews (`typeset-craft-dialog`, `impose-options-dialog`, `images-dialog`), hiding the TOC preview/Title Page chip, cutting the Impose summary chip, and covering the Illustrations DPI hint at 1024.
- **Zooming Spread view on single page 1 frames the empty verso slot and pushes page 1 off-screen.** Pressing Zoom in 3 to 4 times on page 1 leaves only ~2% of page 1 visible at the right edge (double spreads like pages 2-3 zoom cleanly).
- **Impose Options pt-BR label overflows into the next column at `1024x768`.** `"Sequência de cadernos personalizada"` (`scrollWidth: 224`, `clientWidth: 206`) runs into `"Intervalo de páginas da origem"`.
- **Text below WCAG AA (4.5:1) across several tokens in Light and Dark themes.** Light muted `rgb(120,110,98)` (tree word counts 3.69-4.32, Book Options "Live Preview" 3.84, split/group pickers 3.81, diff/signature labels 4.47, Smart Typography count 4.32); Dark accent `rgb(224,122,85)` on tinted badges/pills (3.98-4.41); Amber warning `rgb(148,86,11)` (`status-warnings` 4.38, `image-dpi-*` 4.07-4.27); Dark muted `rgb(150,139,125)` (3.91-4.11).
- **Custom Pages closes Book Options immediately instead of returning to it.** Clicking `book-options-customize-pages` calls `setBookOptionsOpen(false)` (`BookOptionsDialog.tsx:515`), so pressing Escape or Done in Page Design drops back to the canvas instead of Book Options.
- **Smart Typography rule subsets and touching quotes.** When quote marks touch (`'''`, `"'`) or a quote touches a URL, a run with only some rules ticked can give a different result than a run with all rules. A fix changes the all-rules output, so it needs new expected results in `crates/quire-core/src/edit.rs` tests.
- **Native `/api/theme.css` without a custom theme.** It answers `204` with no `Content-Type`, so Chrome logs "Refused to apply style" on every Local Native page load. `web/e2e/test.ts` accepts this error in `BASELINE_RUNTIME_ERRORS`; remove that entry with the fix.
- **Revoked blob URL still loading.** In Browser WASM, `e2e/06-craft-editors.spec.ts` (bulk initials) logs `net::ERR_FILE_NOT_FOUND` for a `blob:` URL in about one run in three: an object URL is revoked while an `<img>` still loads it. Check the effect cleanups that call `URL.revokeObjectURL` (`BookOptionsPreview`, `AssetsDialog`, `PageDesignDialog`, `ImagesDialog`). The test allows this error; remove the allow with the fix.

### Low

- **Pinned Build group overlaps ribbon controls at `760x700` until scrolled.** `btn-more-typeset-options` overlaps `ribbon-compile-book` (33 px, also hiding Justify/Hyphenate/Widow guard labels) and `ribbon-signatures-map` overlaps `ribbon-calibration-btn`, with no visible horizontal scroll cue.
- **Typed numeric values silently snap to step.** Typing `41` in Book Options `input-chapter-top-space` (`step={2}`) stores `42` with no feedback.
- **Developer jargon in bookbinder-facing copy.** Labels and toasts say `"Edit Literary Node"`, `"Node title"`, `"Node kind"`, `"Updated literary node"` (pt-BR `"Editar nó literário"`), and `"Smart typography updated 3 block(s) and 0 title(s)"`.
- **Download page brand, version pill parity, and back button copy.** Header shows plain `"Quire"` text without the logo; Local Native omits the version pill shown on WASM; arriving from `/` still labels the main button `"Back to Studio"`.
- **MCP accepts positional JSON arrays for object patch structs.** `configure_image.spec`, `set_typography.patch`, and `set_imposition.patch` accept JSON arrays as positional tuple structs, making Rust field order an implicit API that bypasses `deny_unknown_fields`.
- **MCP JSON Schema disagrees with runtime on bounds, nullability, and required fields.** `set_typography.patch` and `configure_image.spec` omit `minimum`/`maximum`; 17 nullable enum fields declare `["string","null"]` without `null` in `enum`; `bookshelf.action` and `local_assets.action` omit `required` and silently default `{}` to `list`.
- **`compile_book` on a damaged PDF returns unreadable source bytes for Reading PDF.** Importing a truncated PDF warns on import and `impose_pdf`/`export_test_print` emit valid PDFs, but `reading_pdf_download_url` returns the damaged source bytes unchanged (`pdfinfo` fails).
- **HTTP/1.1 parser leniencies on raw sockets.** `POST /mcp` with a body and no `Content-Length` returns `200` (empty body) instead of `411`; `Content-Length: +40`, duplicate `Mcp-Session-Id` headers (last wins), and unknown HTTP versions (`FOO/9`) return `200` instead of `400`.
- **TOC page numbers carry invisible U+2060 (and U+202C in RTL) in the PDF text layer.** `pdftotext` shows word-joiner bytes before every TOC page number, affecting PDF copy and search.
- **File-type sniffing is inconsistent between PDF and EPUB.** A PDF renamed `.epub` or `.quire` imports as a PDF, while an EPUB renamed `.pdf` is refused (`named .pdf but is not a valid PDF document`).
- **Hover tips on SVG marks are checked in Chromium only.** The Signatures diagram and sheet preview tips use invisible hit rectangles. Check them in Firefox and Safari.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Github issue creation** should start with a template and perhaps fetch the report when the user clicks the 'Report github issue' button on settings.
- **Illustrations** should have an option to click and 'show in Text' view, to let the user where that image is used, if possible with the same thing allowing to show in the other two views too.
- **Text view inline formatting, canonical markup & block alignment.** `TextEditView` and MCP (`read_chapter` / `edit_text`) flatten `Inline` runs to plain text and have no per-block alignment; multi-point edits in `edit_block_text` can silently drop `Strong`/`Emphasis` spans. Render `Inline[]` visually in Text view, add an opt-in lossless canonical inline markup mode (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) shared by UI and MCP in `quire-core`, and evaluate minimal semantic `TextAlign` (`Left`/`Center`/`Right`) preserved from EPUB import.
