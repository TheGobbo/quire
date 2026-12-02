# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Direct editing and alignment of nested blocks.** Allow editing inline text and per-block alignment inside blockquote children, list items, and table cells via MCP (for example via a child index or block path) and in Studio Text view.
- **CSS descendant alignment selectors on EPUB import.** Support descendant selectors such as `.poem p { text-align: center }` in addition to direct element, class, and `tag.class` alignment rules.
- **Plain-mode inline cue and CJK font hint in Text view.** Surface a subtle cue when a Plain-mode block contains footnotes, ruby annotations, or `<br/>` line breaks (or use locked inline tokens), and note in the Browser WASM Text view when CJK glyphs rely on fallback fonts.
- **Balanced desktop manuscript margins in Text view.** Rebalance the left selection gutter and right tool rail padding in `TextEditView` so centered paragraphs sit closer to the optical center of the sheet.
- **EPUB footnote marker deduplication and ruby `<rt>` text tools.** Strip duplicate leading footnote numbers when EPUB `<aside>` bodies repeat their own marker, and consider letting Smart Typography and Find & Replace inspect or transform ruby `<rt>` readings.
