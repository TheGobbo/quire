# Todo

Remove an item when it is done. Do not keep a record of completed work here.

## Ideas & Enhancements

Deferred improvements and feature ideas. Each needs a decision before work starts.

- **Direct editing and alignment of nested blocks.** Allow editing inline text and per-block alignment inside blockquote children, list items, and table cells via MCP (for example via a child index or block path) and in Studio Text view.
- **CSS descendant alignment selectors on EPUB import.** Support descendant selectors such as `.poem p { text-align: center }` in addition to direct element, class, and `tag.class` alignment rules.
- **Plain-mode inline cue and CJK font hint in Text view.** Surface a subtle cue when a Plain-mode block contains footnotes, ruby annotations, or `<br/>` line breaks (or use locked inline tokens), and note in the Browser WASM Text view when CJK glyphs rely on fallback fonts.
- **Cross-OS CI and toolchain pinning.** Add a Windows/macOS `cargo test` matrix leg in CI and evaluate pinning a stable Rust toolchain (`rust-toolchain.toml`) so Windows path/host logic and WASM size stay deterministic across rustc releases.
- **Incremental lens ratchets in `make check` and Playwright.** Promote remaining prose guardrails in [docs/LENSES.md](docs/LENSES.md) into fast deterministic tests: (L3) migrate remaining message-regex checks in `humanizeError.ts` and `editorSlice.ts`/`wasmClient.ts`/`httpClient.ts` to typed error codes and assert `quire-core` diagnostics stay adapter-neutral; (L4) verify `WasmClient`/`HttpClient` surface and `can_typeset: false` parity; (L6) add a fast opposing-extreme Playwright `@matrix-smoke` subset (`en`/`de`/`fr` x `1366x768`/`390x844` x Light/Dark); (L7) add a static Vitest dialog contract check (`useDirtyState` allowlist and window `keydown` modal guards).
- **Deferred pre-existing polish backlog (from blind release audits):**
  - Localize all remaining `WarningCode` engine diagnostics (`inner_gutter_narrow`, `outer_margins_narrow`, `missing_glyphs`, `creep_excessive`, `page_range_*`, `custom_signatures_mismatch`, `spine_thick`, `collation_marks_dense`, `vertical_writing_fallback`, `static_index_pages`, `line_overflow`, `source_pdf_damaged`, `mixed_page_sizes`, `dropped_content`, import warnings) across all 5 catalogs (`en`, `pt-BR`, `es`, `fr`, `de`) via structured warning payloads instead of prose fallthrough (`web/src/features/panels/inspectorWarnings.ts`, `web/src/client/humanizeError.ts`).
  - Include `caption_override` entries in `replace_text` and `apply_smart_typography`, and surface an explicit warning when `edit_block` edits a `source_caption` masked by an active `caption_override` (`crates/quire-core/src/edit/`).
  - Emit a core imposition diagnostic when `leading_blank_pages % 2 == 1` moves logical page 1 onto a verso (`crates/quire-core/src/impose/plan.rs`) instead of computing the badge only in `SignaturesMapDialog.tsx`.
  - Require a `Host` header on HTTP/1.0 `/api/*` and `/mcp` requests (`crates/quire-cli/src/http/router.rs`), map `ThemeCssStore::read()` I/O failures to HTTP `500` rather than `413` (`crates/quire-cli/src/assets/mod.rs`, `router.rs`), and code LAN policy refusals as `forbidden` instead of `invalid_input`.
  - Debounce `BookOptionsDialog` text inputs (`scene_break_glyph`, `toc.title`).
