# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Direct editing and alignment of nested blocks.** Allow editing inline text and per-block alignment inside blockquote children, list items, and table cells via MCP (for example via a child index or block path) and in Studio Text view.
- **CSS descendant alignment selectors on EPUB import.** Support descendant selectors such as `.poem p { text-align: center }` in addition to direct element, class, and `tag.class` alignment rules.
- **Plain-mode inline cue and CJK font hint in Text view.** Surface a subtle cue when a Plain-mode block contains footnotes, ruby annotations, or `<br/>` line breaks (or use locked inline tokens), and note in the Browser WASM Text view when CJK glyphs rely on fallback fonts.
- **Balanced desktop manuscript margins in Text view.** Rebalance the left selection gutter and right tool rail padding in `TextEditView` so centered paragraphs sit closer to the optical center of the sheet.
- **EPUB footnote marker deduplication and ruby `<rt>` text tools.** Strip duplicate leading footnote numbers when EPUB `<aside>` bodies repeat their own marker, and consider letting Smart Typography and Find & Replace inspect or transform ruby `<rt>` readings.
- **Smart Typography OCR quote heuristic around paired quotes and tags.** Refine the `"s` to `’s` OCR fix so paired quotes such as `x"s"`, `x<sup>"s"</sup>`, `<i>x</i>"s"`, and `E=mc<sup>"2"</sup>` stay balanced rather than converting an opening double quote into an apostrophe or closing quote.
- **Guided Tour Step 2 floating card placement.** Prevent the floating `tour-bar` card at Step 2 from overlapping left-pane controls (`left-tab-physical`, `left-tab-literary`, `toggle-exclude-*`) at `1366x768` and `1024x768`, and manuscript text at `1024x768`.
- **Image caption length limit parity.** Align caption size limits between `configure_image.caption_override` (500 characters) and `edit_block` on image blocks (512 KiB).
- **Preserve clean open Text view editor across ~720px viewport resize.** Keep an unmodified open block editor active when crossing the desktop/mobile layout breakpoint (dirty drafts already survive).
