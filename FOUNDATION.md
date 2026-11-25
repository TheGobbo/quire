# Quire — Foundation Blueprint

*Draft for review before writing code. Keep this document short, honest, and grounded in what we actually build.*

## 1. Engineering Principles

Guided by the [No AI Slop Manifesto](https://www.slopmanifesto.com/):
- **Foundation before bricks:** Prove the hardest technical risks (Typst WASM + vector imposition + real EPUB corpus) in small, verifiable spikes before building UI screens.
- **Subtraction over addition:** Every layer, dependency, and UI control must justify its existence.
- **Single source of truth:** One headless engine serves the MCP server, automated tests, and the browser UI—zero duplicated logic.
- **Human taste, automated plumbing:** Show exact layout facts (lines on chapter's final page, signature waste, image DPI) and offer reversible levers instead of hidden heuristics.

## 2. Three-Layer Architecture (Rust Core, Dual-Target)

```text
┌──────────────────────────────────────────────────────────────────────┐
│  Layer 3: Presentation & Adapters (Thin Clients)                     │
│  ├── Web UI (Ribbon + Spread Canvas, Fluent UI v9 / React)           │
│  │     • Hosted on quire.magician.party (calls Rust WASM Worker)     │
│  │     • Embedded inside `quire` binary (calls local Rust HTTP API)  │
│  └── MCP Adapter (stdio `quire mcp` + Streamable HTTP `/mcp`)        │
├──────────────────────────────────────────────────────────────────────┤
│  Layer 2: Typed Action & Query Boundary (Command Bus)                │
│  import_source · inspect_structure · edit_text · set_physical_splits │
│  set_typography · compile_book · inspect_page_health · impose_pdf    │
├──────────────────────────────────────────────────────────────────────┤
│  Layer 1: Headless Rust Core (`quire-core`, format- & UI-agnostic)   │
│  ├── Canonical Document Model (Literary Tree ≠ Physical Books)       │
│  ├── Importer Trait (plug-in boundary; v1 ships `epub`, future:      │
│  │     `txt`, `docx`, `pdf`, `md` without touching core logic)       │
│  ├── Typesetter (native Rust `typst` crates → PDF + layout metrics)  │
│  ├── Diagnostics (short trailing pages, widows, signature waste)     │
│  └── Imposer (vector PDF folio/quarto math, creep, duplex, marks)    │
└──────────────────────────────────────────────────────────────────────┘
```

### Runtime Parity & Distribution
One Rust core compiles to two targets with identical behavior:
1. **Browser WASM (`wasm32-unknown-unknown`) on `quire.magician.party`:** Zero install, offline PWA, zero backend compute. Best for quick access and typical books. Includes full in-memory Undo/Redo and portable `.quire` archive export/import (plus best-effort browser draft recovery in Phase 2), while clearly denoting *Browser Mode* in Settings and recommending the Local Native download for permanent multi-book storage, massive works, persistent asset libraries, and Local MCP.
2. **Local Native Binary (`quire` for Linux / macOS / Windows):** Single executable embedding the static frontend + native Rust core + local web server (`http://127.0.0.1:<port>`) + **Local MCP server** (`http://127.0.0.1:<port>/mcp` and `quire mcp` stdio). Handles 3,000+ chapter books at native memory/speed, persists work in a lightweight `.quire`-backed **Local Bookshelf** with checkpoint history (close and resume anytime without losing edits), saves reusable fonts/initials/ornaments locally, and exposes a one-click **"Copy Local MCP Address"** button in Settings.

### Download, Updates & Date Versioning
- **Versioning:** ISO CalVer **`YYYY.MM.DD`** (e.g., `2026.11.24`, with `.2` only for same-day hotfixes). Cargo/npm package manifests strip leading zeros (`2026.11.24` / `2026.3.5`) for toolchain compatibility while user-facing tags and `/release.json` use `YYYY.MM.DD`.
- **Download & Check for Updates:** Static `/download` view links to GitHub Release binaries + checksums. An explicit, user-triggered **Check for Updates** button fetches a static `/release.json` from `quire.magician.party` (no silent phone-home) and compares `YYYY.MM.DD` strings.

## 3. Core Domain Model (The Secret Sauce)

Most bookbinding tools break down when a single EPUB is too big—or already divided into literary volumes that are *themselves* too thick. We separate four concerns cleanly:

1. **Source & Literary Tree (`source`)**
   - Format-agnostic canonical document AST produced by any `Importer` (EPUB in v1; TXT/DOCX/PDF/Markdown later).
   - Stores imported media assets (`AssetStore`) + parsed ordered literary nodes: `Part` / `LiteraryVolume` / `Book` / `Chapter` / `FrontMatter` / `BackMatter`.
   - Editable chapter content stored as clean, minimal structured text (decoupled from layout styles so changing fonts/margins never touches edits).
2. **Physical Bindings (`volumes[]`)**
   - An ordered partition of the Literary Tree into physical bindable books.
   - Each physical book carries:
     - Its own range of literary nodes (can start/end mid-literary-volume, e.g. *Volume 1, Book 2* → *Physical Book 2*).
     - Explicit physical cover/title metadata (e.g., main title, subtitle *"Volume I — Part 2"*, optional per-book TOC).
     - Independent page count, signature plan, and thickness calculation.
3. **Typography & Layout Spec (`layout`)**
   - Trim size (default A5: `148 × 210 mm`), margins (inner gutter / outer / top / bottom), font family, body size, leading, paragraph indent, recto chapter starts, running headers, scene-break glyphs.
   - **Bring-Your-Own Craft Assets (Mechanism, Not Content):** Quire ships only a minimal, clean set of open-source book fonts so it works out of the box—it does *not* bloat itself by curating font packs or ornament libraries. Instead, it provides first-class layout hooks for user-supplied assets:
     - **Custom fonts** (`.ttf` / `.otf` / `.woff2`).
     - **Custom chapter-initial / historiated drop-cap letters** (as a drop-cap font *or* user-supplied `A`–`Z` / per-chapter woodcut images wrapped cleanly into the opening lines of a chapter) and **custom ornaments / fleurons / scene-break dividers**.
     - *Storage parity:* In **Browser Mode**, custom assets live in the active session / portable project archive (browsers cannot guarantee permanent local libraries). In **Local Native Mode**, Quire saves user fonts, initial sets, and ornaments into a persistent local asset library reusable across projects.
   - Per-chapter/per-image **overrides** (e.g., subtle tracking/leading nudge to pull back a 2-line trailing page; image placement as inline / float / full-page plate + grayscale/levels prep).
4. **Imposition & Print Spec (`imposition`)**
   - Sheet size (default A4: `210 × 297 mm`), fold type (default Folio 2-up; Quarto 4-up later), sheets per signature (default 4 sheets = 16 pages, with balanced distribution), duplex flip edge, creep/shingling (mm), printer X/Y registration offset, blank leaf placement, marks (fold, trim, spine collation).

## 4. UI Strategy (Don't Reinvent the Wheel)

Instead of a custom multi-step wizard, adopt a **Word / desktop studio** workspace:
- **Top Ribbon:** Built with **Fluent UI React v9** (`@fluentui/react-components` — Microsoft's open-source Office design system, including native `Toolbar`, `TabList`, overflow menus, split buttons, and accessible keyboard navigation).
  - Clean workflow tabs: `File` · `Structure & Splits` · `Edit & Text` · `Typeset` · `Images` · `Imposition & Print`
- **Left Pane (collapsible):** Tree switching cleanly between *Literary Structure* and *Physical Books* (drag/split points visible inline).
- **Center Canvas (primary focus):** Live visual spread viewer (rendered pages side-by-side via `pdfjs-dist` or Typst SVG/PNG frames), toggleable to **Text Edit View** (clicking a page/paragraph jumps straight to its source text) and **Imposed Sheet View** (see actual A4 front/back sheets before printing).
- **Bottom Status Bar + Collapsible Inspector:** Always-visible craft telemetry—`Vol 1 · 238 pp · 15 sigs (2 blank) · ~14.2 mm · 2 short chapter ends`—so every tweak in the ribbon gives immediate feedback.

## 5. Phased Plan: Foundation Before Bricks

1. **Phase 0 — Rust Core & Stress-Test Spike (Prove the Hard Parts First)**
   - Initialize the Rust workspace (`quire-core`, `quire-import-epub`, `quire-wasm`, `quire-cli`).
   - Verify direct Rust `typst` compilation + font bundling + layout introspection (exact page counts and per-chapter last-page fill) compiling cleanly to **both** native Linux and `wasm32-unknown-unknown`.
   - Stress-test ingestion, memory footprint, and vector PDF imposition (A4 duplex → A5 folio signatures, creep, marks) on a massive 3,000+ chapter real book (*Lord of the Mysteries*) and an illustrated Gutenberg EPUB.
2. **Phase 1 — Headless Core + Local MCP Server**
   - Complete the format-agnostic `Importer` trait + EPUB importer, hierarchical literary-vs-physical volume splitter, Typst generator, Page-Health diagnostics, and Imposer.
   - Expose all operations via the local MCP server (`stdio` + Streamable HTTP) and run a full iterative bookbinding loop end-to-end—**physically print and fold a test signature on a duplex laser printer** before building the UI.
3. **Phase 2 — Thin Ribbon & Canvas Web UI + Packaging**
   - Wire the Fluent UI v9 Ribbon + Spread Canvas + Text Editor + Download/Settings/Update Check UI to work seamlessly against both the **WASM Web Worker** (hosted at `quire.magician.party`) and the **embedded local `quire` binary** (with one-click copy of the local MCP address).
   - Ship static build to Cloudflare Pages + single-file release binaries tagged with `YYYY.MM.DD`.
