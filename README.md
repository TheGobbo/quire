# Quire

**Quire** is a local-first craft bookbinding engine that turns ebooks (`.epub` in v1; format-agnostic `Importer` trait) into typeset, imposed, print-ready duplex folio signature PDFs.

It is designed around two identical runtime targets from one pure-Rust core:

- **Browser WASM (`quire-wasm` + `web/`)**: client-side `wasm32-unknown-unknown` PWA Studio UI with zero server upload required.
- **Local Native (`quire-cli`)**: single-file executable embedding the Studio Web UI (launchable by double-clicking `quire` or running `quire serve --open`), plus stdio MCP (`quire mcp`), Streamable HTTP LAN MCP (`quire serve --lan`), Local Bookshelf, and persistent craft assets.

See [FOUNDATION.md](FOUNDATION.md) for the architecture, CalVer versioning, and zero-bloat engineering principles.

## Workspace Layout

| Path | Purpose |
|---|---|
| `crates/quire-core` | Pure-Rust domain model, literary/physical structure, text cleanup, Typst 0.15 typesetting, diagnostics, vector folio imposition, calibration sheets, portable `.quire` archives, and privacy-safe trace ring buffer (`wasm32`-clean). |
| `crates/quire-import-epub` | Format-specific EPUB 2/3 adapter implementing `quire_core::importer::Importer`. |
| `crates/quire-wasm` | Thin `wasm-bindgen` adapter wrapping `QuireSession` for browser workers. |
| `crates/quire-cli` | Native binary (`quire`) embedding the Studio UI, hosting CLI commands, stdio MCP, Streamable HTTP LAN MCP, Local Bookshelf, and the local craft asset library. |
| `web/` | Thin Ribbon & Canvas Studio Web UI (React + Vite + `Q*` primitive facade over `@ui-sdk/react`, pure CSS design tokens, i18n-ready, dual WASM/Native `QuireClient`). |

## Building & Testing

### Full Build (WASM + Studio UI + Embedded Native Executable)

```bash
./scripts/build-all.sh
```

### Rust Workspace

```bash
cargo fmt --all -- --check
cargo clippy --all --workspace --all-targets -- -D warnings
cargo test --all --workspace
cargo check --target wasm32-unknown-unknown -p quire-wasm
cargo build --release -p quire-cli
```

### Studio Web UI

```bash
cd web
pnpm install
pnpm build:wasm
pnpm typecheck && pnpm lint && pnpm build
pnpm test       # Playwright dual-runtime E2E (Browser WASM + Local Native)
```

### Optional Local Dev Accelerator (`blaze`)

If you have [`blaze`](https://github.com/alecmocatta/blaze) installed locally, you can optionally use it for faster incremental `check`/`test` loops during development. Keep standard `cargo` for formatting, clippy, WASM checks, CI, and release builds.

## Launching & CLI / MCP Usage

```bash
# Double-click `quire` (or run with no arguments) to start local Studio and open your browser:
quire

# Run embedded Studio UI + Streamable HTTP MCP server (loopback-only without --lan)
quire serve --open --port 7420
quire serve --lan --port 7420 --token <secret> --verbose

# Print ready-to-paste Claude Code (--scope user) and JSON MCP setup snippets
quire mcp-config
quire mcp-config --lan --port 7420

# Run local stdio MCP server (no background daemon)
quire mcp [--verbose]

# Generate a 1-sheet A4 duplex alignment calibration PDF
quire calibrate --out calibration-a4.pdf --flip short

# Benchmark ingestion, typesetting, diagnostics, and imposition on an EPUB
quire stress path/to/book.epub --chapters 1..20 --out-dir ./out
```

Set `QUIRE_LOG=debug` (or pass `--verbose`) to mirror privacy-safe structured trace events to `stderr`, or call the `get_traces` MCP tool for a zero-book-text diagnostic bundle.
