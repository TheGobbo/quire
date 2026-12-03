# Contributing to Quire

Read [FOUNDATION.md](../FOUNDATION.md) for what Quire is and why, and [AGENTS.md](../AGENTS.md)
for the architecture boundaries and engineering rules. Both apply to people and agents alike.

## Setup

The [README](../README.md#prerequisites-building-from-source) lists the prerequisites and how
to install them.

```bash
make install   # frontend dependencies
make build     # WASM, Studio UI, and release native binary
```

## Make Targets

| Target | Use |
|---|---|
| `make check` | Rust fmt, clippy, tests, the `ts-rs` contract and wasm32 typecheck, then TypeScript, Vitest, and ESLint. PR CI runs the same checks, builds `web/dist`, and gates the release WASM size. |
| `make ts-bindings` | Regenerate `web/src/client/generated/core.ts` after you change a `quire-core` type that `crates/quire-core/tests/ts_bindings.rs` exports. |
| `make wasm` / `make front` / `make back` | Rebuild one part: the WASM package, `web/dist`, or the native binary (`DEV=1` for debug). `make wasm` fails above the `24.50 MiB` size budget. |
| `make e2e` | Rebuild the WASM, `web/dist`, and the debug binary, then run Playwright against Browser WASM and Local Native. Local only: PR CI does not run it. |
| `make serve` / `make dev-web` | Run the native server or the Vite dev server. |

## Contract Changes

The Rust types are the source of truth. `QuireSession` with `CoreCommand` and `CoreOutput`
owns command semantics: the CLI, HTTP, and MCP adapters route commands through `CoreCommand`,
and `quire-wasm` binds `QuireSession` methods directly. Change the type in `crates/quire-core`,
run `make ts-bindings`, and commit the regenerated `core.ts` with the Rust change. `make check`
fails when the two disagree.

`schemars` derives each MCP tool input schema from its argument struct. A tool that takes a
`quire-core` struct needs no separate edit. A tool with a `*McpArgs` wrapper (in
`crates/quire-core/src/command.rs` or `crates/quire-cli/src/mcp/args.rs`) needs the new field added
to the wrapper too. A new `QuireSession` method needs its `quire-wasm` binding.

## Scope

Quire follows the [No AI Slop Manifesto](https://www.slopmanifesto.com/). Before you open a pull
request, check that:

- the change fits what Quire is (see "What Quire Is Not" in the README),
- every new dependency, control, setting, and string earns its place,
- the change is the smallest one that solves the problem, and deferred work goes to
  [TODO.md](../TODO.md).

A pull request that adds a feature nobody asked for, or a layer that only wraps another, will
be asked to shrink.
