# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Direct editing and alignment of nested blocks.** Allow editing inline text and per-block alignment inside blockquote children, list items, and table cells via MCP (for example via a child index or block path) and in Studio Text view.
- **CSS descendant alignment selectors on EPUB import.** Support descendant selectors such as `.poem p { text-align: center }` in addition to direct element, class, and `tag.class` alignment rules.
- **Plain-mode inline cue and CJK font hint in Text view.** Surface a subtle cue when a Plain-mode block contains footnotes, ruby annotations, or `<br/>` line breaks (or use locked inline tokens), and note in the Browser WASM Text view when CJK glyphs rely on fallback fonts.
- **Cross-OS CI and toolchain pinning.** Add a Windows/macOS `cargo test` matrix leg in CI and evaluate pinning a stable Rust toolchain (`rust-toolchain.toml`) so Windows path/host logic and WASM size stay deterministic across rustc releases.
- **Minor pre-existing polish backlog (from blind release audit R2):**
  - Require a `Host` header on HTTP/1.0 `/api/*` and `/mcp` requests (`crates/quire-cli/src/http/router.rs`).
  - Map `ThemeCssStore::read()` I/O failures to HTTP `500` rather than `413` (`crates/quire-cli/src/assets/mod.rs`, `router.rs`), and code LAN policy refusals as `forbidden` instead of `invalid_input`.
  - Check `activeVolumeId` staleness in `setImagesModalOpen` (`web/src/state/store/uiSlice.ts`), close IndexedDB connections in `finally` in `draftStore.ts`, replace the remaining 3 message-regex checks (`editorSlice.ts`, `wasmClient.ts`, `httpClient.ts`) with `QuireError.code`, and debounce `BookOptionsDialog` text inputs (`scene_break_glyph`, `toc.title`).
