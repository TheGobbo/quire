# Quire — Goal & Objectives

**Target URL:** `https://quire.magician.party` (static deployment on Cloudflare Pages, zero backend VMs)
**Project Root:** `/home/exati/Sandbox/quire`

## Goal

Give amateur and craft bookbinders a single, cross-platform workspace to turn books (EPUB in v1; extensible to TXT, DOCX, PDF, and more later) into **typeset, imposed, print-ready PDFs**—running entirely on the user's own machine.

## Versioning

Quire uses **date versioning (CalVer)** instead of SemVer: **`YYYY.MM.DD`** (e.g., `2026.11.24`, appending `.2` only if a second release ships the same day). Unambiguous across locales, chronologically sortable for release tags and update checks, and immediately tells a binder how current their copy is.

## Core Objectives (v1)

1. **Zero-Server, Local-First Execution (Two Modes, One Rust Core)**
   - **Browser Mode (`quire.magician.party`):** Drag-and-drop a book in the browser; all parsing, editing, typesetting, diagnostics, and imposition run locally in WebAssembly + Web Workers. Static Cloudflare Pages deployment, offline-capable PWA.
   - **Local Native App Mode (`quire` binary):** Optional single-file native download (Linux / macOS / Windows) embedding the exact same web UI and Rust engine—delivering native multi-core speed, no browser RAM cap for massive 3,000+ chapter books, and a built-in **Local MCP server**.
   - **Download & Check for Updates:** A built-in Download page and on-demand "Check for Updates" action (reading a static `/release.json`—no background tracking) plus one-click copy of the local MCP address in Settings.
   - Portable project export/import (single archive file) so users own their edits and never lose work to browser storage clearing.

2. **Craft-First Physical Defaults**
   - Out-of-the-box defaults tuned for a real home bindery: **A4 paper**, **standard B&W laser duplex printer**, **A5 folio** folded signatures (with room to grow cleanly to Letter, Quarto/Octavo, and custom trim sizes).
   - Print-ready output includes signature balancing, creep/shingling compensation, duplex flip control (short-edge / long-edge), optional fold/trim/collation marks, and a 1-sheet duplex alignment calibration page.

3. **Real Multi-Volume & Sub-Volume Splitting**
   - Strictly separate the **literary hierarchy** (Work → Literary Volume / Part → Book → Chapter) from the **physical bindable books** (Physical Book 1, 2, …).
   - First-class support for long works where a *literary volume itself* must be split across multiple physical books (e.g., *Volume 1, Book 2* or *Volume 4, Book 3*), with per-book page count, signature fit, and estimated text-block thickness.

4. **Closing the Typesetting ↔ Imposition Feedback Loop**
   - Eliminate waste and ugly pages *before* printing: detect single-line widows/orphans, short trailing chapter pages (1–4 lines spilling onto a new page), and signature overflow (e.g., 2 pages spilling into a new 16-page signature).
   - Provide clean text editing (fixing OCR typos, stripping Gutenberg boilerplate, smart typography) and image handling (inline vs. full-page plate, grayscale/levels print cleanup, DPI warnings) coupled directly to live page/signature diagnostics.

5. **Strict Separation of Craft Engine and UI (MCP-First)**
   - Every core capability lives in a headless, UI-agnostic engine and is exposed through a typed tool surface (**MCP** + identical browser worker API).
   - Both a human using the web UI and an AI/CLI workflow via MCP operate on the exact same project model—making iterative back-and-forth tuning (fixing typos, nudging spacing, splitting volumes, minimizing blank pages) deterministic and inspectable.

6. **Familiar, Low-Friction Interface**
   - A Word/desktop-publisher-style **Ribbon on top + Document Canvas in the center**, built from mature open-source UI components rather than reinventing bespoke multi-step wizards.

## Explicit Non-Goals (for v1)

To keep the tool sharp, reviewable, and free of bloat:
- **No paid servers, accounts, or cloud storage.**
- **No 3D shelf previews, case-making shopping lists, or bench checklists.** Focus ruthlessly on producing an immaculate, print-ready text block PDF.
- **No Calibre or external binary dependencies** required to run the web app.
- **No opaque "one-click magic"** that silently mangles typography—automate the plumbing, surface clear diagnostics, and keep taste in the binder's hands.

## Definition of Done for v1

Take three real, messy test EPUBs (a classic Project Gutenberg novel, an illustrated Gutenberg edition, and a massive multi-volume webnovel):
1. Clean, split (including splitting inside a literary volume), fix typos, resolve trailing 1-line pages, and minimize wasted signature leaves—via MCP *and* via the Ribbon UI.
2. Export imposed A4 → A5 folio PDFs directly from the browser.
3. **Print, fold, and physically verify the sheets on a real duplex laser printer.**
