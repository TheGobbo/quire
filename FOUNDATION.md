# Quire: Foundation Blueprint

*Keep this document short, honest, and grounded in what we actually build.*

## 1. Engineering Principles

Guided by the [No AI Slop Manifesto](https://www.slopmanifesto.com/):
- **Foundation before bricks:** Prove the hardest technical risks (Typst WASM + vector imposition + real EPUB/PDF corpus) before adding surface polish.
- **Subtraction over addition:** Every layer, dependency, and UI control must justify its existence.
- **Single source of truth:** One headless Rust engine serves the CLI, MCP server, WASM worker, automated tests, and the browser UI via one session API (`QuireSession` with `CoreCommand`/`CoreOutput`), generated TypeScript contracts (`ts-rs`), and derived MCP schemas (`schemars`), with zero duplicated domain logic.
- **Human taste, automated plumbing:** Show exact layout facts (lines on chapter's final page, signature waste, image DPI) and offer reversible levers instead of hidden heuristics.

## 2. Three-Layer Architecture (Rust Core, Dual-Target)

```text
┌──────────────────────────────────────────────────────────────────────┐
│  Layer 3: Presentation & Adapters (Thin Clients)                     │
│  ├── Web UI (Ribbon + Spread Canvas, React + Zustand + @ui-sdk Q*)   │
│  │     • Hosted on quire.magician.party (calls Rust WASM Worker)     │
│  │     • Embedded inside `quire` binary (calls local Rust HTTP API)  │
│  └── CLI & MCP Adapter (stdio `quire mcp` + Streamable HTTP `/mcp`)  │
├──────────────────────────────────────────────────────────────────────┤
│  Layer 2: Typed Session Boundary (`QuireSession`)                    │
│  `CoreCommand`/`CoreOutput`: inspect_structure · edit_text ·         │
│  set_physical_splits · set_typography · compile_book · impose_pdf    │
│  Session methods: import, `.quire` archives, fonts, custom assets    │
│  CLI/HTTP/MCP route `CoreCommand`; `quire-wasm` binds the session    │
│  Contracts: `ts-rs` → `web/src/client/generated/core.ts` (DTOs)      │
│             `schemars` → live MCP tool input schemas                 │
├──────────────────────────────────────────────────────────────────────┤
│  Layer 1: Headless Rust Core (`quire-core`, format- & UI-agnostic)   │
│  ├── Canonical Document Model (Literary Tree ≠ Physical Books)       │
│  ├── Importers (`quire-import-epub` + built-in PDF import)           │
│  ├── Typesetter (native Rust `typst` crates → PDF/SVG + metrics)     │
│  ├── Diagnostics (short trailing pages, widows, DPI, structured code)│
│  └── Imposer (vector PDF 2/4/8/16-up, per-leaf creep, duplex, marks) │
└──────────────────────────────────────────────────────────────────────┘
```

### Runtime Parity & Distribution
One Rust core compiles to two targets with identical behavior:
1. **Browser WASM (`wasm32-unknown-unknown`) on `quire.magician.party`:** Zero install, offline PWA, zero backend compute. Includes full in-memory Undo/Redo, portable `.quire` archive export/import, and best-effort IndexedDB draft recovery, while clearly denoting *Browser Mode* in Settings and recommending the Local Native download for permanent multi-book storage, massive works, persistent asset libraries, and Local MCP.
2. **Local Native Binary (`quire` for Linux / macOS / Windows):** Single executable embedding the static frontend + native Rust core + local web server (`http://127.0.0.1:<port>`) + **Local MCP server** (`http://127.0.0.1:<port>/mcp` and `quire mcp` stdio). Handles 3,000+ chapter books at native memory/speed, persists work in a `.quire`-backed **Local Bookshelf** with checkpoint history, saves reusable fonts/initials/ornaments/custom page artwork locally, and exposes copyable MCP snippets in Settings.

### Download, Updates & Date Versioning
- **Versioning:** ISO CalVer **`YYYY.MM.DD`** (e.g., `2026.11.25`, with `.2` only for same-day hotfixes). The root `Cargo.toml` `[workspace.package]` version is the single source; it strips leading zeros where Cargo requires it, while user-facing tags and `/release.json` use `YYYY.MM.DD`. `web/package.json` has no `version` field.
- **Download & Check for Updates:** Static `/download` view links to GitHub Release binaries + checksums. An explicit, user-triggered **Check for Updates** button fetches a static `/release.json` from `quire.magician.party` (no silent phone-home) and compares `YYYY.MM.DD` strings.

## 3. Core Domain Model (The Secret Sauce)

Most bookbinding tools break down when a single EPUB is too big, or already divided into literary volumes that are *themselves* too thick. We separate four concerns cleanly:

1. **Source & Literary Tree (`source`)**
   - Format-agnostic canonical document AST produced by `quire-import-epub`, or direct pre-typeset pages imported in `quire-core` (which unlocks imposition without re-typesetting; the engine advertises `ProjectCapabilities` so UI controls enable/disable from one source of truth).
   - Stores imported media assets (`AssetStore`) + parsed ordered literary nodes: `Part` / `LiteraryVolume` / `Book` / `Chapter` / `FrontMatter` / `BackMatter`.
   - Editable chapter content stored as clean, minimal structured text (decoupled from layout styles so changing fonts/margins never touches edits).
2. **Physical Bindings (`volumes[]`)**
   - An ordered partition of the Literary Tree into physical bindable books.
   - Each physical book carries:
     - Its own range of literary nodes (can start/end mid-literary-volume, e.g. *Volume 1, Book 2* → *Physical Book 2*).
     - Explicit physical cover/title metadata (main title, subtitle *"Book 2"*, author line, optional per-book TOC, custom title/divider/end-page artwork).
     - Independent page count, signature plan, and thickness calculation.
3. **Typography & Layout Spec (`layout`)**
   - Trim size (default A5: `148 × 210 mm`), margins (inner gutter / outer / top / bottom), font family, body size, leading, paragraph indent, recto chapter starts, running headers, drop caps, scene-break glyphs, LTR/RTL binding and independent text flow.
   - **Bring-Your-Own Craft Assets (Mechanism, Not Content):** Quire ships only a minimal, clean set of open-source book fonts so it works out of the box; it does *not* bloat itself by curating font packs or ornament libraries. Instead, it provides first-class layout hooks for user-supplied assets:
     - **Custom fonts** (`.ttf` / `.otf` / `.ttc`).
     - **Custom woodcut drop-cap initials** (`A`–`Z` / per-chapter images), **scene-break ornaments / fleurons**, and **custom full-page artwork** for title, divider, and end-of-book pages.
     - *Storage parity:* In **Browser Mode**, custom assets live in browser storage and portable `.quire` exports. In **Local Native Mode**, Quire saves them into a persistent local asset library reusable across projects.
   - Per-chapter/per-image **overrides** (subtle tracking/leading nudges to pull back a 2-line trailing page; image placement as inline / full-page plate / hidden + grayscale/contrast/brightness prep; keep-with-next block attachment).
4. **Imposition & Print Spec (`imposition`)**
   - Sheet size (default A4: `210 × 297 mm`), fold formats (**Folio 2-up**, **Quarto 4-up**, **Octavo 8-up**, and **Sextodecimo 16-up**), sheets per signature (balanced, uniform, single booklet, perfect bound, or custom schedule), duplex flip edge & manual-duplex modes, per-leaf fold creep/shingling (mm), printer X/Y registration offset, blank leaf placement & flyleaves, source page range & PDF page rotation, and bindery marks (fold, trim, spine collation, sewing stations & kettle stitches).

## 4. UI Strategy (Focused Craft Studio)

Instead of a multi-step wizard, Quire uses a focused desktop studio workspace built on accessible headless primitives (`@ui-sdk/react`) wrapped in lightweight Studio `Q*` components (`web/src/ui/`), with modular Zustand state (`web/src/state/store/`), Vitest unit tests, and dual-runtime Playwright E2E coverage:
- **Top Ribbon:** Compact single-row header (`TopBar`) with five workflow tabs (`File` · `Structure` · `Edit` · `Typeset` · `Impose`), plus keyboard-driven `Ctrl+K` Command Palette and a collapsible toolbar panel.
- **Left Pane (collapsible):** Tree switching cleanly between *Chapters* (literary hierarchy) and *Books* (physical books, or PDF source summary + signature map).
- **Center Canvas (primary focus):** Live facing-page **Spread** viewer (fast per-chapter Typst SVG preview and compiled PDF spreads via `pdfjs-dist`), toggleable to **Text** (paginated manuscript block editor with docked Smart Typography / Find & Replace panels and Illustrations Studio) and **Sheets** (imposed front/back sheet preview with non-printing fold guides and Signatures Map).
- **Bottom Status Bar + Collapsible Craft Inspector:** Always-visible craft telemetry (`Book 1 of 2 · 238 pp · 15 sigs (2 blank) · ~14.2 mm · 2 short ends`), plus a tabbed Craft Inspector for trailing pages, widows/orphans, image DPI, per-chapter overrides, and structured warnings.

## 5. Verification & Release Discipline

- **Rust Core & Adapters (`make check-rust`):** `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` (run again on `quire-core` with `--features ts-rs,schemars`), workspace unit/integration tests (`quire-core`, `quire-import-epub`, `quire-cli`), `ts-rs` TypeScript contract generation check, and a `wasm32-unknown-unknown` typecheck (`cargo check`, no release build).
- **Frontend (`make check-web`):** Strict TypeScript build (`tsc -b`), Vitest unit test suite (`pnpm test:unit`), and ESLint (`pnpm lint`).
- **Dual-Runtime E2E (`make e2e`):** Full Playwright suite executed against both the **Browser WASM** build and the embedded **Local Native** `quire` binary. It is a local gate: PR CI does not run it.
- **Packaging:** Static Cloudflare Pages build + single-file native release binaries tagged with `YYYY.MM.DD`. `make wasm` and PR CI fail when `quire_wasm_bg.wasm` exceeds `24.50 MiB`, which keeps it under the Cloudflare Pages `25 MiB` per-file limit.

## 6. Deliberate Tradeoffs & Decision Anchors

These entries are pinned product and engineering tradeoffs, not bugs or missing features. Do not
reverse them (even if a fresh audit flags them) without explicit user approval; check `git log`
for prior rationale before changing any pinned policy. When a decision needs a full
multi-alternative writeup (or this list grows past ~15 entries), graduate it to
`docs/adr/NNNN-slug.md` and keep a one-line pointer here.

### Product & Domain
- **`DA-01` Color & raster prep (`L1` vs `L2`):** `ImageSpec.grayscale` stays `false` by default,
  because inkjets and color or B&W lasers handle color PDFs natively. Grayscale and
  brightness/contrast levels are opt-in for raster images (with white-paper alpha compositing).
  SVG images are not rasterized to apply them; they emit an explicit warning and keep their
  original colors. *Revisit when:* users need deterministic grayscale preflight for SVG plates.
- **`DA-02` No automatic back-of-book index rewriter (`L1` vs `L2`):** Source-index remapping is
  brittle across editions and publishers. Quire does not scrape `#Page_N` anchors or
  regex-rewrite hardcoded index page numbers; it emits an explicit diagnostic warning on included
  `Index` sections that contain static page numbers, so the binder can exclude or edit them.
  *Revisit when:* EPUB index semantics can be mapped deterministically from AST anchors.
- **`DA-03` Calibration sheet decoupled from Typst (`L1` vs `L2`, `L8`):**
  `generate_calibration_sheet` stays a standalone pure-vector `lopdf` sheet (minimal toner, zero
  typesetting coupling). It only measures paper-feed registration and duplex flip, and Quire
  never talks to CUPS/IPP printer drivers directly. *Revisit when:* Quire adds an explicit native
  print-spooler layer.
- **`DA-04` Vertical CJK (`vertical-rl` / `tategaki`) (`L1` vs `L2`):** This waits on upstream
  Typst: `0.15.1` has no vertical text layout (`unimplemented!("vertical text layout")`). Rather
  than faking it with rotated-glyph hacks, Quire supports horizontal CJK, native `<ruby>`
  furigana, and RTL folio imposition, and warns on `writing-mode: vertical-rl`. *Revisit when:*
  upstream Typst ships native vertical text layout.
- **`DA-09` Bindery proofing & external bridges, not authoring or DTP (`L1`, `L2`, `L6`, `L7`, `L8`):**
  Quire edits existing manuscripts for print readiness (spot fixes, block deletion, Find & Replace,
  Smart Typography, per-block alignment, tag-wrapping markup bar, single-page binder inserts such as
  title verso/credits/colophon and dedication, and print-prep image framing with Download All /
  Replace All) and controls book-wide typography plus imposition. Quire deliberately stays out of
  prose authoring from scratch ("new blank book"), WYSIWYG / `contentEditable` / ProseMirror rich
  editors, cross-block word-processor surgery (split/merge/reorder blocks or table-structure editing),
  and photo-editor or DTP features (free-shape non-uniform crop, text wrap around irregular art,
  straighten/auto-trim, per-paragraph font/color overrides, or raw LaTeX editing). Heavy writing
  belongs in LibreOffice, Word, Google Docs, Pages, Scrivener, or Obsidian; artwork in Canva, GIMP,
  or Photoshop; bespoke page spreads in Affinity Publisher, InDesign, or raw Typst, connected via
  clean import/export bridges and Pre-Typeset PDF imposition. *Revisit when:* a single core operation
  earns its cross-layer cost strictly for print-prep cleanup without adding a competing document
  model.
- **`DA-10` Shared UI kit & single responsive feature body (`L2`, `L3`, `L6`, `L7`):**
  Desktop docks/dialogs and phone sheets mount the same feature body component inside a shared
  responsive shell rather than forking desktop vs phone logic. Shared interaction patterns (direct
  frame/handle manipulation, fixed-height non-shifting preview stages with corner pending spinners,
  single-flight dry runs, keyboard/long-press tips, unified Escape order, and `ContractBounds` from
  `quire-core`) live once in `web/src/ui/` (verified in the Kitchen Sink) and are reused across
  screens. *Revisit when:* a phone surface needs genuinely different domain semantics rather than
  container layout.

### Repo, CI & Distribution
- **`DA-05` CI and Pages trigger policy (`L3` vs `L8`, commit `188a8b7`):**
  `.github/workflows/ci.yml` runs on `pull_request`, `workflow_dispatch`, and `workflow_call`
  (from `release.yml`), intentionally not on every `push` to `main`. Pages deployment runs on
  demand or release tags. *Revisit when:* `main` switches to external multi-contributor direct
  merges requiring post-push CI.
- **`DA-06` Dual-runtime E2E is a local gate (`L4`, `L6` vs `L8`):** Full Playwright E2E against
  both Browser WASM and Local Native runs locally (`make e2e`), not in PR CI. *Revisit when:*
  CI runner budget covers dual-runtime browser + WASM builds without slowing PR feedback.
- **`DA-07` Mechanism, not bundled content packs (`L1` vs `L8`):** Quire ships only a minimal
  open-source book font set and zero curated ornament or extra font packs so
  `quire_wasm_bg.wasm` stays safely below the `24.50 MiB` budget (`25 MiB` Cloudflare Pages
  limit). *Revisit when:* WASM asset loading moves to optional on-demand fetches.
- **`DA-08` Loopback-only local server (`L2`, `L5`):** `quire serve` binds only canonical loopback
  addresses (`127.0.0.1` / `::1`) with no built-in LAN listener or bearer-token auth layer. Remote
  access goes through an encrypted SSH tunnel (`ssh -L 7420:127.0.0.1:7420 user@host`) or a USB
  `adb reverse tcp:7420 tcp:7420` forward using the same port, giving the remote browser a secure
  `http://localhost` context with the full app instead of a read-only LAN subset. *Revisit when:*
  Quire introduces an explicit multi-device TLS and pairing architecture.
