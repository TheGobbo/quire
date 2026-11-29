# What Quire Is Not (Non-Goals & Deliberately Unchanged Tradeoffs)

---

## 1. Not a Multi-Tenant LAN SaaS or Cloud Server
- **What we didn't build:** User accounts, RBAC, multi-tenant SQL databases, collaborative editing, or hard per-tenant resource quotas.
- **Why:** Quire is a single-user, local-first bookbinding studio. Loopback (`127.0.0.1`) is the default; `--lan` is an opt-in bearer-token convenience for reaching your own machine from another local device or agent.
- **What we built instead:** Bounded in-memory HTTP sessions (evicting empty probes before protecting loaded projects) plus a lightweight local **Bookshelf** (`~/.local/share/quire/bookshelf/` backed by `.quire` archives and rolling checkpoints) so you can close and resume long hand-edited books without losing work.

## 2. Not a General HTML/CSS-to-PDF Engine or Desktop DTP Suite (InDesign / Scribus)
- **What we didn't build:** Full EPUB CSS fidelity, custom inline colors, CSS floats/multi-column grids, fixed-layout comics, MathML, nested tables-in-tables, or raw Typst code-injection escape hatches.
- **Why:** Physical bookbinding needs consistent typographic rhythm (uniform leading, margins, running heads, baseline alignment)—not inherited e-reader CSS quirks. Quire deliberately normalizes input into a clean canonical book AST (`Paragraph`, `Heading`, `BlockQuote`, `List`, `Table`, `SceneBreak`, `Image`, `Emphasis`, `Strong`, `Superscript`, `Subscript`, `Ruby`, `Footnote`).

## 3. Not a Forced B&W-Only Laser Pipeline (or Prepress CMYK RIP)
- **What we didn't change:** `ImageSpec.grayscale` stays `false` by default; vector SVGs are not rasterized or color-hacked when `grayscale: true` is requested; no PDF/X-4 CMYK separation or Pantone/ICC spot-color management.
- **Why:** Many craft binders print on inkjets or color lasers, and B&W laser printers already print color PDFs cleanly without forcing a default flag flip. B&W grayscale + brightness/contrast levels are first-class opt-in levers for raster images (with white-paper alpha compositing), and SVG images emit an explicit warning if raster grayscale/levels are requested on them.

## 4. Not an Automatic Back-of-Book Index / Page-Reference Rewriter (v1)
- **What we didn't build:** Heuristic scraping of Gutenberg `#Page_N` anchors or regex rewriting of hardcoded page numbers inside imported `Index` sections.
- **Why:** Prior art shows automatic source-index remapping is notoriously brittle across editions and publishers, and adds format-specific hacks to `quire-core`.
- **What we built instead:** An explicit diagnostic warning whenever an included `Index` node contains static page numbers—letting the binder exclude it, edit it manually, or have an MCP agent transform it cleanly.

## 5. Not a Bundled Mega-Font or Clipart Pack
- **What we didn't build:** Bundling multi-tens-of-MB CJK / Arabic / Hebrew / display font suites or curated ornament/woodcut packs inside the binary or WASM bundle.
- **Why:** *Mechanism, not content* (`FOUNDATION.md`). Shipping minimal clean open-source Latin book fonts keeps startup instant and the Browser WASM bundle lean.
- **What we built instead:** Exact `FontInfo.coverage` missing-glyph and missing Bold/Italic diagnostics up front, lightweight local auto-discovery of already-installed system book/multilingual fonts in Native mode (shared in memory across sessions, never bundled in the binary or `.quire` archives), plus persistent user-supplied fonts, woodcut drop-caps, and ornaments via `local_assets` (portable inside `.quire` archives).

## 6. Not a Typst-Coupled Calibration Tool or Printer Driver
- **What we didn't change:** `generate_calibration_sheet` remains a standalone pure-vector `lopdf` sheet rather than a Typst-compiled document, and Quire does not talk to CUPS/IPP/printer drivers directly.
- **Why:** A calibration sheet exists solely to measure physical paper-feed registration error (`X`/`Y` mm shift, scaling, and duplex flip edge) with minimal toner—routing it through Typst adds coupling and ink without changing printer mechanics.

## 7. Deferred Beyond v1 (Intentional Scope Boundaries)
- **Vertical CJK (`vertical-rl` / `tategaki`) typesetting:** Upstream Typst `0.15.1` does not yet implement vertical text layout (`unimplemented!("vertical text layout")`). Rather than faking vertical Japanese/Chinese with brittle rotated-glyph hacks, Quire v1 supports horizontal CJK, native Japanese `<ruby>` furigana, and right-bound (`rtl`) folio imposition, while detecting CSS `writing-mode: vertical-rl` on EPUB import and warning explicitly that text falls back to horizontal layout until upstream Typst adds native vertical shaping.
- **Additional input formats** (`TXT`, `Markdown`, `DOCX`): The `Importer` trait boundary is in place, while current releases focus on `EPUB` (editable literary typesetting) and `PDF` (pre-typeset direct imposition).
- **Specialty non-folded bindings** (Japanese stab, saddle-stitch cover wraps, novelty miniature/zines): Quire focuses on traditional sewn signature bookbinding — **Folio (2-up)**, **Quarto (4-up)**, **Octavo (8-up)**, and **Sextodecimo (16-up)** signatures (with balanced or custom schedules, per-leaf creep/shingling, auto & manual duplex, registration offsets, sewing-station guides, and fold/trim/collation marks).
- **Cover / dust-jacket / case-wrap designer:** Interior textblock and imposed signatures come first.
- **Silent auto-updaters or telemetry:** Updates will be explicit, user-triggered static version checks only; trace bundles remain local, opt-in, and redacted.

## 8. Browser WASM Mode Is Not a Drop-In Replacement for Native on Giant Books
- **What Browser Mode intentionally does not promise:** Permanent multi-book local storage, persistent cross-project asset libraries, Local MCP, or unbounded RAM for 3,000+ chapter webnovels (limited by `wasm32`'s 4 GiB address space and browser storage eviction).
- **Why:** Browser Mode runs 100% client-side with zero server compute for instant offline access and typical books; the single-file Native `quire` binary exists specifically for massive works, the Local Bookshelf, persistent craft assets, and Local MCP.
