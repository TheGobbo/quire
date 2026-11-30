# Agent Guide

This file is the one set of rules for coding and QA agents working on Quire. Read
[FOUNDATION.md](FOUNDATION.md) for the product and its principles. For QA work, follow
[docs/QA_PLAYBOOK.md](docs/QA_PLAYBOOK.md).

## Architecture Boundaries

Quire has three layers. Each change belongs in the layer that owns it.

1. **Headless Rust core.** `crates/quire-core` holds the domain model, typesetting,
   diagnostics, and imposition. `crates/quire-import-epub` turns EPUB into the core's
   document model. Neither knows about HTTP, the browser, or the UI.
2. **Typed contracts.** `CoreCommand` and `CoreOutput` are the only way in and out of the core.
   `ts-rs` generates `web/src/client/generated/core.ts` from them, and `schemars` derives the
   MCP tool input schemas. Never edit the generated file by hand: change the Rust type and run
   `make ts-bindings`.
3. **Thin adapters.** `crates/quire-cli` (CLI, HTTP server, MCP), `crates/quire-wasm`
   (browser worker), and `web/` (Studio UI) translate requests into core commands and render
   the results.

Domain math (page counts, signatures, creep, spine thickness, splits) lives only in the core. If
an adapter needs a number, the core returns it. `@ui-sdk/*` imports stay inside `web/src/ui/`;
the rest of the frontend uses the `Q*` components exported from there.

## Built-in Agent Surfaces

Drive and inspect Quire through these surfaces instead of scraping pixels or calling private code.

**Backend (MCP).**

- `quire mcp` runs an MCP server over stdio.
- `quire serve` serves the Studio and MCP over HTTP at `POST /mcp`. Call `initialize` first and
  send the returned `Mcp-Session-Id` header on every later request.
- Discover the tools and their schemas with `tools/list`. Do not hard-code the tool list.

**Frontend (`window.__quireAgent`).** The Studio installs this bridge before React renders. It
wraps `@ui-sdk/react/agent` and adds Quire facts:

| Method | Use |
|---|---|
| `snapshot()` | Every component with its ref, label, state, and actions. |
| `visibleSnapshot()` | The same, without components that left the page. |
| `query({ text, within, kind, closed: true })` | Find components and list items, including closed tabs and selects. Async. Rejects `closed: true` while a modal is open. |
| `act({ steps })` | Run many steps in one call, by ref or label. Stops at the first failure. |
| `subscribe(listener)` | Hear every component change from a person or an agent. Returns an unsubscribe function. |
| `getCraftTelemetry()` | Runtime, compile state, volume (`null` with no book), pages, sheets, signatures, unsaved state, draft count, Spread page, Text view scroll, last toast, and last error. |
| `waitForCompile(timeoutMs)` | Resolve when the compile state is `ready` or `error`. |
| `auditLayout()` | One JSON report of clipped controls, overflow, open dialogs and panels, controls below a dialog's fold, contrast (top modal only while one is open), disabled-state parity, overlapping bar controls, overlays over footers and `data-agent-watch` previews, and uncaught runtime errors. |
| `clearRuntimeErrors()` | Empty the runtime error buffer that `auditLayout()` reports. |
| `tools` | JSON Schemas for `snapshot`, `query`, and `act`, for a model's tool list. |

`act()` calls component APIs without hit-testing, so pair it with `auditLayout().occludedControls`
or pointer clicks to check that a control can be reached. `waitForCompile()` waits for a full
compile to reach `ready` or `error`, never the `idle` state after an import.

Steps inside `data-agent-confirm` need a person. The bridge refuses them by design.

## Engineering Rules

**Sibling Sweep Rule.** A bug in one dialog, store slice, or MCP tool is often in its siblings
too. Before you close a fix, check every sibling (all dialogs, all slices, all tools that share
the pattern) and fix or record each one. For dialogs this includes the save and dirty-guard
model: apply, cancel, Escape, and unsaved-change guards behave the same across sibling dialogs.

**Preview Fidelity Rule.** A live preview in a dialog matches what the core outputs, or it says
clearly that it is approximate. Mark preview regions with `data-agent-watch=""` so
`auditLayout()` reports overlays that cover them.

**Invariant-Over-Ball-of-Mud Test Rule.** Test the rules the system must keep: state-machine
transitions, contract round trips, and layout grammar (see `web/e2e/13-ribbon-layout.spec.ts`).
Do not mock large parts of the app to pin one output. A visual or animation change needs
screenshots in Light and Dark before and after.

**Style & Copy Discipline.**

- Write plain, factual prose without filler or em-dashes. Comments explain invariants the code
  cannot show and never narrate what the code already says.
- Colors come from tokens in `web/src/styles/tokens.css`. Every user-facing string goes through
  i18n across all shipped catalogs in `web/src/i18n/locales/` (`en`, `pt-BR`, `es`, `fr`, `de`).
  Unit suffixes, `aria-label`s, `title`s, and core diagnostics shown to the user count as
  user-facing strings.

**Scope.** Do the task you were given. Every new layer, dependency, control, or string must
justify itself (see the Manifesto in FOUNDATION.md). Record deferred work in
[TODO.md](TODO.md) instead of growing the change.

## Verification

Run these before you report a change as done:

| Command | What it checks |
|---|---|
| `make check` | Rust fmt, clippy, tests, the `ts-rs` contract, the wasm32 build, then TypeScript, Vitest, and ESLint. |
| `make ts-bindings` | Regenerates `web/src/client/generated/core.ts` after a contract change. |
| `make front` | Builds `web/dist`. The native binary embeds it, so rebuild before native tests. |
| `make e2e` | Builds the debug `quire` and runs Playwright against Browser WASM and Local Native. |
| `make build` | Full build: WASM, Studio, and the release native binary. |

E2E tests fail on any uncaught page error or `console.error`. A test that causes one on purpose
declares it with `runtimeErrors.allow(/pattern/)` (see `web/e2e/test.ts`).
