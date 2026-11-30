# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Bugs & Issues

Priority fixes and verified defects.

- **Smart Typography rule subsets and touching quotes.** When quote marks touch (`'''`, `"'`) or a quote touches a URL, a run with only some rules ticked can give a different result than a run with all rules. A fix changes the all-rules output, so it needs new expected results in `crates/quire-core/src/edit.rs` tests.
- **Hover tips on SVG marks are checked in Chromium only.** The Signatures diagram and sheet preview tips use invisible hit rectangles. Check them in Firefox and Safari.
- **Native `/api/theme.css` without a custom theme.** It answers `204` with no `Content-Type`, so Chrome logs "Refused to apply style" on every Local Native page load. `web/e2e/test.ts` accepts this error in `BASELINE_RUNTIME_ERRORS`; remove that entry with the fix.
- **Revoked blob URL still loading.** In Browser WASM, `e2e/06-craft-editors.spec.ts` (bulk initials) logs `net::ERR_FILE_NOT_FOUND` for a `blob:` URL in about one run in three: an object URL is revoked while an `<img>` still loads it. Check the effect cleanups that call `URL.revokeObjectURL` (`BookOptionsPreview`, `AssetsDialog`, `PageDesignDialog`, `ImagesDialog`). The test allows this error; remove the allow with the fix.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Github issue creation** should start with a template and perhaps fetch the report when the user clicks the 'Report github issue' button on settings.
- **Illustrations** should have an option to click and 'show in Text' view, to let the user where that image is used, if possible with the same thing allowing to show in the other two views too.
- **Text view inline formatting, canonical markup & block alignment.** `TextEditView` and MCP (`read_chapter` / `edit_text`) flatten `Inline` runs to plain text and have no per-block alignment; multi-point edits in `edit_block_text` can silently drop `Strong`/`Emphasis` spans. Render `Inline[]` visually in Text view, add an opt-in lossless canonical inline markup mode (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) shared by UI and MCP in `quire-core`, and evaluate minimal semantic `TextAlign` (`Left`/`Center`/`Right`) preserved from EPUB import.
