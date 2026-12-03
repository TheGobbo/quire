# Quire

Turning an EPUB into a sewn book usually means bouncing between Calibre, a word processor, PDF croppers, and an imposition tool. **Quire** is a local-first bookbinding studio that puts the whole process in one place: from **EPUB** (or **pre-typeset PDF**) to imposed, print-ready **Folio, Quarto, Octavo, and Sextodecimo** duplex signatures, entirely on your own machine.

## Inspiration & Thanks

Quire was inspired by how cumbersome and varied existing EPUB-to-imposition workflows and tutorials were. Special thanks to:

- [Bookbinder-JS](https://github.com/momijizukamori/bookbinder-js): browser-based bookbinding imposition
- [Four Keys Book Arts](https://www.youtube.com/watch?v=Aump7R8eVyk): EPUB bookbinding tutorial
- [Bitter Melon Bindery](https://www.youtube.com/watch?v=Pd3rSTje5Cs): EPUB bookbinding tutorial
- [MatthewsBindery](https://www.youtube.com/watch?v=sx-k85GNWa8): EPUB bookbinding tutorial
- [Das Bookbinding](https://youtu.be/EGuED0m51lc): Imposition tutorial

## About

It all runs from a single pure-Rust core:

- **Browser Mode (`quire-wasm` + `web/`)**: client-side `wasm32-unknown-unknown` offline-capable PWA Studio with zero file uploads.
- **Desktop App / CLI (`quire-cli`)**: single-file native executable embedding the Studio Web UI (double-click `quire` or run `quire serve --open`), plus stdio MCP (`quire mcp`), Streamable HTTP LAN MCP (`quire serve --lan`), Local Bookshelf, and persistent craft assets.

See [FOUNDATION.md](FOUNDATION.md) for the architecture, CalVer versioning (`YYYY.MM.DD`), and engineering principles.
To contribute, read [CONTRIBUTING.md](.github/CONTRIBUTING.md). Coding and QA agents follow [AGENTS.md](AGENTS.md).

## Workspace Layout

| Path | Purpose |
|---|---|
| `crates/quire-core` | Pure-Rust domain model, literary/physical structure, text cleanup, Typst 0.15 typesetting, diagnostics, pure-Rust vector Folio/Quarto/Octavo/Sextodecimo imposition, calibration sheets, portable `.quire` archives, and privacy-safe trace ring buffer (`wasm32`-clean). |
| `crates/quire-import-epub` | Format-specific EPUB 2/3 adapter implementing `quire_core::importer::Importer`. |
| `crates/quire-wasm` | Thin `wasm-bindgen` adapter wrapping `QuireSession` for browser workers. |
| `crates/quire-cli` | Native binary (`quire`) embedding the Studio UI, hosting CLI commands, stdio MCP, Streamable HTTP LAN MCP, Local Bookshelf, and the local craft asset library. |
| `web/` | Static landing page (`/`), Thin Ribbon & Canvas Studio Web UI (`/studio`), and Download page (`/download`) built with React + Vite + `@ui-sdk/react` and dual WASM/Native `QuireClient`. |

## Prerequisites (Building from Source)

| Tool | Install | Notes |
|---|---|---|
| Rust stable + `wasm32-unknown-unknown` | `rustup target add wasm32-unknown-unknown` | |
| `wasm-bindgen-cli` | `cargo install wasm-bindgen-cli --version <version> --locked` | Must match the `wasm-bindgen` version in `Cargo.lock`. `make wasm` prints the exact command when the CLI is missing. |
| `binaryen` (`wasm-opt`) | Your package manager, or a [Binaryen release](https://github.com/WebAssembly/binaryen/releases) | Required by CI, release tags, and Pages deploys, and required to stay safely under the `24.50 MiB` release WASM size budget. Without it `make wasm` skips `wasm-opt -Oz --converge` (unoptimized release WASM is ~`24.07 MiB`, near the ceiling, while `wasm-opt` shrinks it to ~`21.9 MiB`), and the size budget still applies. |
| Node.js 22+ | [nodejs.org](https://nodejs.org/) | |
| pnpm 10+ | [pnpm.io](https://pnpm.io/installation) | |

## Building & Testing

### Quick Commands (`Makefile`)

```bash
make build       # Full build: quire-wasm + Studio UI (web/dist) + release native binary
make front       # Rebuild Studio Web UI only (web/dist)
make wasm        # Rebuild release quire-wasm (web/src/wasm-pkg); fails above the 24.50 MiB size budget
make back        # Rebuild native executable only (add DEV=1 for fast debug build)
make native      # Rebuild Studio UI + native executable (skips WASM)
make dev         # Fast debug native build + serve on loopback (or make dev-lan for --lan)
make serve       # Run ./target/release/quire serve (or make serve-lan for --lan)
make check       # Run make check-rust and make check-web
make e2e         # Rebuild WASM + UI + debug binary, then run the dual-runtime Playwright E2E suite (or make e2e-record for videos)
make report      # Open the Playwright HTML report & recordings
make release     # Stamp today's CalVer, run make check, commit and tag (DRY_RUN=1, VERSION=, PUSH=1)
```

### Rust Workspace (`make check-rust`)

```bash
cargo fmt --all -- --check
cargo clippy --all --workspace --all-targets -- -D warnings
cargo clippy -p quire-core --features ts-rs,schemars --all-targets -- -D warnings
cargo test --all --workspace
cargo test -p quire-core --features ts-rs --test ts_bindings
cargo check --target wasm32-unknown-unknown -p quire-wasm
```

### Studio Web UI (`make check-web`)

`make check-web` bootstraps dev WASM bindings automatically if `web/src/wasm-pkg` is missing. To run the steps manually:

```bash
cd web
pnpm install --frozen-lockfile
pnpm build:wasm   # the typecheck reads web/src/wasm-pkg; rerun after a change under crates/
pnpm typecheck && pnpm test:unit && pnpm lint
```

### Dual-Runtime E2E (`make e2e`)

```bash
make e2e   # make wasm + make front + cargo build -p quire-cli, then pnpm test:e2e in web/
```

CI runs the Rust and Web checks and builds `web/dist` on pull requests, manual runs, and tagged
releases (before native binaries are built or published). It gates the release WASM size on every
release tag and manual run, and on pull requests when `crates/`, `Cargo.toml`, `Cargo.lock`,
`web/scripts/build-wasm.mjs`, or `.github/workflows/ci.yml` change. CI does not run the E2E suite:
run `make e2e` locally.

### Optional Local Dev Accelerator (`blaze`)

If you have [`blaze`](https://github.com/alecmocatta/blaze) installed locally, you can optionally use it for faster incremental `check`/`test` loops during development. Keep standard `cargo` for formatting, clippy, WASM checks, CI, and release builds.

## Launching & CLI / MCP Usage

```bash
# Double-click `quire` (or run with no arguments) to start local Studio and open your browser:
quire

# Run embedded Studio UI + Streamable HTTP MCP server (loopback-only without --lan)
quire serve --open --port 7420
# --lan binds 0.0.0.0; --token (or QUIRE_TOKEN) requires a bearer token on /mcp and /api/*
quire serve --lan --port 7420 --token <secret> --verbose

# Print ready-to-paste Claude Code (--scope user) and JSON MCP setup snippets
quire mcp-config
quire mcp-config --lan --port 7420 --token <secret>

# Run local stdio MCP server (no background daemon)
quire mcp [--verbose]

# Generate a 1-sheet A4 duplex alignment calibration PDF
quire calibrate --out calibration-a4.pdf --flip short

# Benchmark ingestion, typesetting, diagnostics, and imposition on an EPUB
quire stress path/to/book.epub --chapters 1..20 --out-dir ./out
```

`--lan` serves plain HTTP (no TLS) and does not require a token. Use `--lan` only on trusted local networks, and pass `--token` (or `QUIRE_TOKEN`) on shared networks; without `--token`, every device on your network can use the server with no authentication, and Quire prints a warning at startup. In `--lan` mode, the server enforces two layers of host write protection:

- **Disabled for every client (including `127.0.0.1`):** custom `theme.css` writes (`POST` and `DELETE /api/theme.css`) and server shutdown (`POST /api/shutdown`).
- **Restricted to the host machine (loopback TCP peer only):** compile page limit overrides (`set_compile_limit`, `POST /api/compile-limit`), Bookshelf writes (`bookshelf` `save` and `delete`), and Local Assets writes (`local_assets` `register_font`, `register_asset`, and `remove`).

Host file paths are never accepted over HTTP.

Set `QUIRE_LOG=debug` (or pass `--verbose`) to mirror privacy-safe structured trace events to `stderr`, or call the `get_traces` MCP tool for a zero-book-text diagnostic bundle.

### First-Run Notes for Unsigned Desktop Binaries

Release binaries are currently community-built without paid code-signing certificates:

- **macOS:** On first launch, open `Quire.app` once, then allow it under **System Settings -> Privacy & Security -> Open Anyway**.
- **Windows:** If SmartScreen prompts on `quire.exe`, click **More info -> Run anyway** (you can verify the SHA-256 checksum from `SHA256SUMS.txt` first).
- **Linux:** Extract the tarball and run `./quire` (requires glibc 2.39+ / Ubuntu 24.04 or newer). To add it to your desktop app menu, copy `quire` onto your `PATH` (for example `~/.local/bin/quire`), `quire.desktop` to `~/.local/share/applications/`, and `quire.svg` to `~/.local/share/icons/hicolor/scalable/apps/`.

## What Quire Is Not

Guided by the [No AI Slop Manifesto](https://www.slopmanifesto.com/):

- **Not a cloud service or multi-tenant SaaS.** Local-first and single-user; `--lan` is opt-in access from your own network, with a bearer token when you pass `--token`.
- **Not InDesign, Scribus, or a full HTML/CSS-to-PDF engine.** EPUBs are normalized into a canonical book AST for consistent book typography: no CSS floats, fixed-layout comics, MathML, or raw Typst injection.
- **Not a prepress CMYK RIP or printer driver.** No PDF/X-4 or spot-color separations and no CUPS/IPP integration; grayscale and levels are opt-in for raster images.
- **Not a cover/case designer or non-folded specialty binding tool.** Focuses on sewn folded signatures: Folio, Quarto, Octavo, and Sextodecimo.
- **Not a bundled mega-font or clipart pack.** Ships minimal open-source book fonts; bring your own fonts, drop caps, ornaments, and page art.
- **No silent auto-updates or telemetry.** Update checks are static and only run when you ask; traces stay local and redacted.
- **Browser Mode is not meant for 3,000+ chapter works.** Bounded by `wasm32` memory and browser storage; use the native `quire` binary for very large books, the Local Bookshelf, persistent assets, and Local MCP.

## Todo

Deferred work and known gaps are in [TODO.md](TODO.md).

## License

Quire is released under the [MIT License](LICENSE).
