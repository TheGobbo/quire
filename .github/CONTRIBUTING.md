# Contributing to Quire

Read [FOUNDATION.md](../FOUNDATION.md) for what Quire is and why, and [AGENTS.md](../AGENTS.md)
for the architecture boundaries and engineering rules. Both apply to people and agents alike.

## Setup

You need Rust stable with the `wasm32-unknown-unknown` target, `wasm-bindgen-cli` at the
version in `Cargo.lock`, Node.js 22+, and pnpm 10+. `binaryen` (`wasm-opt`) is optional and
shrinks the WASM file. The [README](../README.md#prerequisites-building-from-source) has the
install commands.

```bash
make install   # frontend dependencies
make build     # WASM, Studio UI, and release native binary
```

## Make Targets

| Target | Use |
|---|---|
| `make check` | Everything CI runs: Rust fmt, clippy, tests, contract and wasm32 checks, then TypeScript, Vitest, and ESLint. |
| `make ts-bindings` | Regenerate `web/src/client/generated/core.ts` after you change a `CoreCommand` or `CoreOutput` type. |
| `make wasm` / `make front` / `make back` | Rebuild one part: the WASM package, `web/dist`, or the native binary (`DEV=1` for debug). |
| `make e2e` | Playwright against Browser WASM and Local Native. |
| `make serve` / `make dev-web` | Run the native server or the Vite dev server. |

## Contract Changes

The Rust types are the source of truth. Change the type in `crates/quire-core`, run
`make ts-bindings`, and commit the regenerated `core.ts` with the Rust change. `make check`
fails when the two disagree. MCP schemas come from the same types through `schemars`, so they
need no separate edit.

## Scope

Quire follows the [No AI Slop Manifesto](https://www.slopmanifesto.com/). Before you open a pull
request, check that:

- the change fits what Quire is (see "What Quire Is Not" in the README),
- every new dependency, control, setting, and string earns its place,
- the change is the smallest one that solves the problem, and deferred work goes to
  [TODO.md](../TODO.md).

A pull request that adds a feature nobody asked for, or a layer that only wraps another, will
be asked to shrink.
