# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Bugs & Issues

Priority fixes and verified defects, ordered by severity.

### Low

- **Typed numeric values silently snap to step.** Typing `41` in Book Options `input-chapter-top-space` (`step={2}`) stores `42` with no feedback.
- **Hover tips on SVG marks are checked in Chromium only.** The Signatures diagram and sheet preview tips use invisible hit rectangles. Check them in Firefox and Safari.
- **Guided Tour floating card briefly covers a dialog opened during the 1.1 s step-celebration pause.** While `celebrating` freezes tour layout between steps (for example, opening Illustrations right after Compile finishes step 4), the floating card waits until the next step starts before switching to its top banner.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Github issue creation** should start with a template and perhaps fetch the report when the user clicks the 'Report github issue' button on settings.
- **Illustrations** should have an option to click and 'show in Text' view, to let the user where that image is used, if possible with the same thing allowing to show in the other two views too.
- **Text view inline formatting, canonical markup & block alignment.** `TextEditView` and MCP (`read_chapter` / `edit_text`) flatten `Inline` runs to plain text and have no per-block alignment; multi-point edits in `edit_block_text` can silently drop `Strong`/`Emphasis` spans. Render `Inline[]` visually in Text view, add an opt-in lossless canonical inline markup mode (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) shared by UI and MCP in `quire-core`, and evaluate minimal semantic `TextAlign` (`Left`/`Center`/`Right`) preserved from EPUB import.
