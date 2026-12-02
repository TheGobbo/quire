# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Bugs & Issues

Priority fixes and verified defects, ordered by severity.

### Low

- **Session-scope Local Native upload and download tokens.** `POST /api/upload` and `/api/files/{token}` use 128-bit CSPRNG tokens with 1-hour expiry, but tokens are not currently tied to the creating MCP session and survive `DELETE /mcp`. Scope them to their owning session and revoke on session close.
- **0 ms edit-to-Escape dirty-guard timing edge.** Pressing Escape within ~30 ms of editing a field in `ImagesDialog` (and sibling dialogs using `useReportDirty`) can close before dirty state commits on the next render. Flush dirty state synchronously on input change.
- **Duplex flip hover tip covers the adjacent panel heading.** In `ImposeOptionsDialog`, hovering the Duplex flip preview places the tooltip below the panel over the Printer feed order title.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Text view inline formatting, canonical markup & block alignment.** `TextEditView` and MCP (`read_chapter` / `edit_text`) flatten `Inline` runs to plain text and have no per-block alignment; multi-point edits in `edit_block_text` can silently drop `Strong`/`Emphasis` spans. Render `Inline[]` visually in Text view, add an opt-in lossless canonical inline markup mode (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>`) shared by UI and MCP in `quire-core`, and evaluate minimal semantic `TextAlign` (`Left`/`Center`/`Right`) preserved from EPUB import.
- **Long-dialog scroll cue.** Add a subtle scroll cue on long option dialogs such as Impose Options when controls sit below the fold on desktop viewports.
- **Spread and Text view reading-position sync and draft visibility.** Map reading position cleanly across Spread and Text view switches without clobbering uncommitted drafts, and surface a clickable unsaved-draft count in the status bar while outside Text view.
- **Signature gathering controls ownership.** Evaluate consolidating Uniform and Balance signature controls between Impose Options and Signatures Map so binders configure gathering structure in one place.
- **Iconography and craft copy consistency pass.** Replace overloaded `Sparkles` icons across six distinct actions with craft-specific glyphs, unify DPI warning wording across the status bar, Inspector, and Export Preflight, clarify the `ld` suffix in the Typeset ribbon, and refine minor secondary copy nits (Bookshelf same-minute duplicate labels, French ribbon duplicate "Bibliothèque" label, German Smart Typography hyphenation, Dark Signatures Map leaf contrast).
