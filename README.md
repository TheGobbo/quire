# Quire

**Quire** is a local-first craft bookbinding engine that turns ebooks (`.epub` in v1; format-agnostic `Importer` trait) into typeset, imposed, print-ready duplex folio signature PDFs.

It is designed around two identical runtime targets from one pure-Rust core:

- **Browser WASM (`quire-wasm`)**: client-side `wasm32-unknown-unknown` engine with zero server upload required.
- **Local Native (`quire-cli`)**: single-binary CLI, stdio MCP server (`quire mcp`), and Streamable HTTP LAN MCP server (`quire serve --lan`).

See [FOUNDATION.md](FOUNDATION.md) for the architecture, CalVer versioning, and zero-bloat engineering principles.

## Workspace Layout

| Crate | Purpose |
|---|---|
| `crates/quire-core` | Pure-Rust domain model, literary/physical structure, text cleanup, Typst 0.15 typesetting, diagnostics, vector folio imposition, calibration sheets, portable `.quire` archives, and privacy-safe trace ring buffer (`wasm32`-clean). |
| `crates/quire-import-epub` | Format-specific EPUB 2/3 adapter implementing `quire_core::importer::Importer`. |
| `crates/quire-wasm` | Thin `wasm-bindgen` adapter wrapping `QuireSession` for browser workers. |
| `crates/quire-cli` | Native binary (`quire`) hosting CLI commands, stdio MCP, Streamable HTTP LAN MCP, and the local craft asset library. |

## Building & Testing

Standard Cargo commands are canonical:

```bash
cargo fmt --all -- --check
cargo clippy --all --workspace --all-targets -- -D warnings
cargo test --all --workspace
cargo check --target wasm32-unknown-unknown -p quire-wasm
cargo build --release -p quire-cli
```

### Optional Local Dev Accelerator (`blaze`)

If you have [`blaze`](https://github.com/alecmocatta/blaze) installed locally, you can optionally use it for faster incremental `check`/`test` loops during development. Keep standard `cargo` for formatting, clippy, WASM checks, CI, and release builds.

## CLI & MCP Usage

```bash
# Print ready-to-paste Claude Code (--scope user) and JSON MCP setup snippets
quire mcp-config
quire mcp-config --lan --port 7420

# Run Streamable HTTP MCP server on your LAN (loopback-only without --lan)
quire serve --lan --port 7420 --token <secret> --verbose

# Run local stdio MCP server (no background daemon)
quire mcp [--verbose]

# Generate a 1-sheet A4 duplex alignment calibration PDF
quire calibrate --out calibration-a4.pdf --flip short

# Benchmark ingestion, typesetting, diagnostics, and imposition on an EPUB
quire stress path/to/book.epub --chapters 1..20 --out-dir ./out
```

Set `QUIRE_LOG=debug` (or pass `--verbose`) to mirror privacy-safe structured trace events to `stderr`, or call the `get_traces` MCP tool for a zero-book-text diagnostic bundle.
