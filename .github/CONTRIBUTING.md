# Contributing to Quire

Read [FOUNDATION.md](../FOUNDATION.md) for what Quire is and why, and [AGENTS.md](../AGENTS.md)
for the architecture boundaries and engineering rules. Both apply to people and agents alike.

## Setup

| Tool | Install | Notes |
|---|---|---|
| Rust and `wasm32-unknown-unknown` | `rustup` installs both from `rust-toolchain.toml` | |
| `wasm-bindgen-cli` | `cargo install wasm-bindgen-cli --version <version> --locked` | Must match the `wasm-bindgen` version in `Cargo.lock`. `make wasm` prints the exact command when the CLI is missing. |
| `binaryen` (`wasm-opt`) | Your package manager, or a [Binaryen release](https://github.com/WebAssembly/binaryen/releases) | CI, release tags, and Pages deploys need it. Without it, `make wasm` skips `wasm-opt -Oz --converge` and the release WASM may not fit the size budget. |
| Node.js 22+ | [nodejs.org](https://nodejs.org/) | |
| pnpm 11 | [pnpm.io](https://pnpm.io/installation) | `packageManager` in `web/package.json` pins the version. CI installs the same one. |

```bash
make install   # frontend dependencies
make build     # WASM, Studio UI, and release native binary
```

## Make Targets

| Target | Use |
|---|---|
| `make check` | Rust fmt, clippy, tests, the `ts-rs` contract and wasm32 typecheck, then TypeScript, Vitest, ESLint, and maintenance script tests. PR CI runs the same checks and builds `web/dist`. It builds the release WASM and gates its size only when a PR changes `crates/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `web/scripts/build-wasm.mjs`, or `.github/workflows/ci.yml`; manual runs and release tags always do. |
| `make ts-bindings` | Regenerate `web/src/client/generated/core.ts` from the types listed in `crates/quire-core/tests/suite/ts_bindings.rs`. Run it after you change one of them, and add a new shared type to that list first. |
| `make wasm` / `make front` / `make back` | Rebuild one part: the WASM package, `web/dist`, or the native binary (`DEV=1` for debug). `make wasm` fails above the `24.50 MiB` size budget, and `make front` above the first-visit transfer budget. |
| `make audit` | Check the Rust and web dependencies for security advisories and licenses. Needs [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) and the network. `make release` runs it, because a new advisory stops the release workflow. PR CI runs it only when `Cargo.lock`, `deny.toml`, `web/pnpm-lock.yaml`, `web/pnpm-workspace.yaml`, `Makefile` or `ci.yml` change. To accept an advisory, add it to `deny.toml` (Rust) or `auditConfig` in `web/pnpm-workspace.yaml` (web) with the reason. |
| `make prune-target` | Prune Cargo `target/` caches unused for `DAYS` (default `7`; `DRY_RUN=1` to preview; run with no active Cargo build). |
| `make e2e` | Rebuild the WASM, `web/dist`, and the debug binary, then run Playwright against Browser WASM and Local Native, plus the Firefox and WebKit smoke spec. Local only: PR CI does not run it. |
| `make bench` | Optional. Time import, split, typesetting, imposition, editing and the Studio previews on a 3,000-chapter book in both runtimes, and compare with `scripts/bench-baseline.json`. Takes about 6 minutes on an idle machine. Run it when a change touches one of those paths and before a release. It is not part of `make check` or CI. `ARGS="--core"` skips the Studio, `ARGS="--unlimited"` adds the one-volume stress test, and `ARGS="--update"` records a new baseline after a deliberate change. |
| `make serve` / `make dev-web` | Run the native server or the Vite dev server. |

`make help` lists every target and option.

## Debugging

```bash
QUIRE_LOG=debug quire serve      # or --verbose: mirror privacy-safe trace events to stderr
quire stress path/to/book.epub --chapters 1..20 --out-dir ./out   # time import, typesetting, diagnostics, and imposition
```

The `get_traces` MCP tool exports a privacy-safe diagnostic trace bundle, with no book text or host paths.

[`blaze`](https://github.com/alecmocatta/blaze) can speed up local `check` and `test` loops. Keep
plain `cargo` for formatting, clippy, WASM checks, CI, and release builds.

## Release Notes

Write the release notes in [CHANGELOG.md](../CHANGELOG.md) under `## Unreleased`. Give
`### Highlights` one to six bullets, each starting with a bold feature name and stating what
changed for a binder. Keep each to 100 characters including Markdown. Indent wrapped lines
by two spaces. The 2026.12.27 entry shows the format.

Put explanations and minor fixes under `### Details` or other subsections. `make release`
stamps the version and copies only the highlights into the tag. The GitHub workflow checks
the same highlights in the tagged changelog and links to the full entry.

## Contract Changes

The Rust types are the source of truth. `QuireSession` with `CoreCommand` and `CoreOutput`
owns command semantics: the CLI, HTTP, and MCP adapters route commands through `CoreCommand`,
and `quire-wasm` passes the same commands as JSON through `execute_command`. A new
`CoreCommand` variant therefore needs no `quire-wasm` binding. `quire-wasm` binds only binary
transfers (commands that take or return bytes) and small JSON helpers for core asset and font
rules. Change the type in `crates/quire-core`, run `make ts-bindings`, and commit the regenerated
`core.ts` with the Rust change. `make check` fails when the two disagree.

`schemars` derives each MCP tool input schema from its argument struct. A tool that takes a
`quire-core` struct needs no separate edit. A tool with a `*McpArgs` wrapper in
`crates/quire-cli/src/mcp/args.rs` needs the new field added to the wrapper too.

## Scope

Quire follows the [No AI Slop Manifesto](https://www.slopmanifesto.com/). Before you open a pull
request, check that:

- the change fits what Quire is (see [What Quire is not](../README.md#what-quire-is-not)),
- every new dependency, control, setting, and string earns its place,
- the change is the smallest one that solves the problem, and deferred work goes to
  [TODO.md](../TODO.md).

A pull request that adds a feature nobody asked for, or a layer that only wraps another, will
be asked to shrink.
