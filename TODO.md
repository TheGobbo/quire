# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Bugs & Issues

Priority fixes and verified defects, ordered by severity.

### Low

- **Hover tips on SVG marks are checked in Chromium only.** The sheet preview hit rectangles now carry `pointerEvents="all"` and `HoverTipLayer` handles `SVGElement`/`Text` targets, but runtime verification in Firefox and Safari still needs to be run on those browsers.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.
- **Confetti* use or extract and merge into our codebase (for less dependencies) the canvas-confetti library to have a more performant and realistic confetti animation to use when the tutorial is complete.
- **Github issue creation** should start with a template and perhaps fetch the report when the user clicks the 'Report github issue' button on settings.
- **Illustrations** should have an option to click and 'show in Text' view, to let the user where that image is used, if possible with the same thing allowing to show in the other two views too.
- **Text view inline formatting, canonical markup & block alignment.** `TextEditView` and MCP (`read_chapter` / `edit_text`) flatten `Inline` runs to plain text and have no per-block alignment; multi-point edits in `edit_block_text` can silently drop `Strong`/`Emphasis` spans. Render `Inline[]` visually in Text view, add an opt-in lossless canonical inline markup mode (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) shared by UI and MCP in `quire-core`, and evaluate minimal semantic `TextAlign` (`Left`/`Center`/`Right`) preserved from EPUB import.
