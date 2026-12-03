# Agent Guide

This file is the one set of rules for coding and QA agents working on Quire. Read
[FOUNDATION.md](FOUNDATION.md) for the product and its principles. For QA work, follow
[docs/QA_PLAYBOOK.md](docs/QA_PLAYBOOK.md).

## Architecture Boundaries

Quire has three layers. Each change belongs in the layer that owns it.

1. **Headless Rust core.** `crates/quire-core` holds the domain model, typesetting,
   diagnostics, and imposition. `crates/quire-import-epub` turns EPUB into the core's
   document model. Neither knows about HTTP, the browser, or the UI.
2. **Typed contracts.** `QuireSession` with `CoreCommand` and `CoreOutput` owns command
   semantics. The CLI, HTTP, and MCP adapters route commands through `CoreCommand`; `quire-wasm`
   binds `QuireSession` methods directly. `ts-rs` exports the shared `quire-core` DTOs to
   `web/src/client/generated/core.ts`, and `schemars` derives the MCP tool input schemas. Never
   edit the generated file by hand: change the Rust type and run `make ts-bindings`.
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
| `getCraftTelemetry()` | `runtime`, `compileState`, `volumeId` (`null` with no book), `pages`, `sheets`, `signatures`, `blanks`, `spineMm`, `shortTrailing`, `widows`, `imageWarnings`, `pageDirection`, `canvasView`, `dryRunSummary`, `hasUnsavedChanges`, `textDraftCount`, `activeSpreadPage`, `textScrollTop`, `lastToast`, and `lastError`. |
| `waitForCompile(timeoutMs)` | Resolve when the compile state is `ready` or `error`. On timeout it returns the current telemetry without throwing. |
| `auditLayout()` | One JSON report: `viewport`, `theme`, `locale`, `runtime`, `agentControls`, `clippedControls`, `horizontalOverflows`, `openDialogs` (modals and docked panels), `belowFoldControls`, `contrastIssues` (top modal only while one is open), `disabledParityIssues`, `overlappingControls`, `overlayOverlaps` (footers and `data-agent-watch` previews), `occludedControls`, and `runtimeErrors`. |
| `clearRuntimeErrors()` | Empty the runtime error buffer that `auditLayout()` reports. |
| `tools` | JSON Schemas for `snapshot`, `query`, and `act`, for a model's tool list. |

`act()` calls component APIs without hit-testing, so pair it with `auditLayout().occludedControls`
or pointer clicks to check that a control can be reached. `waitForCompile()` waits for a full
compile to reach `ready` or `error`, never the `idle` state after an import. It reads the state
as it is now: a change that re-imposes after a short debounce still shows the earlier `ready`
until the timer fires, so confirm the result with a telemetry value that changed.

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

### Anti-Debt Guardrails

- **Cohesion-first modularization.** Split a file or function when it bundles distinct
  responsibilities that hurt reading or maintenance, never to reach a line or byte count. Keep a
  large Rust integration suite as `tests/<suite>/main.rs` plus modules: one binary, one Typst
  link.
- **WASM size budget.** `web/src/wasm-pkg/quire_wasm_bg.wasm` stays at or below `24.50 MiB`
  (`make wasm` warns above `24.00 MiB`; the Cloudflare Pages cap is `25 MiB`). Run `make wasm`
  after a core dependency or serialization change. Do not add a second `serde_json` reader or
  formatter, or a crate the core can do without.
- **Mirror Rule.** Do not add a TypeScript mirror of a core default, bound, or grammar: add the
  field to the core contract. A mirror kept for performance carries `// mirrors <rust path>` and
  a parity test.
- **Backend HTTP and MCP contracts.** Every MCP error populates `_meta.quire_error`. Every HTTP
  route that touches a session goes through one shared panic-isolated session wrapper. A write
  that persists on the host declares its LAN policy through one shared gate. Core diagnostics
  never name a UI menu path or an adapter.
- **Frontend store and modal contracts.** A mutating action called by a dialog or toast returns
  a boolean or result, and the caller reads it before it clears a draft or shows success. An
  async write scoped to a selection checks a captured sequence or generation. A guarded dialog
  uses the `useDirtyState` sync ref and the standard footer exit styling. Window-level `keydown`
  listeners return early while a `[role="dialog"], [role="alertdialog"]` is open, and window file
  drops return early over confirmation alerts or asset-upload dialogs.
  Prefer `useStudioSelector` or `useStudioShallow` over a bare `useStudio()`.
- **Dead-code, CSS, i18n, and E2E floor.** Zero `#[allow(dead_code)]` in production code, zero unused locale keys,
  zero unresolved CSS module keys, zero em-dashes in UI or CLI copy, a unique numeric prefix for
  each E2E spec, and deterministic waits (no new `page.waitForTimeout` sleeps).

## Verification

Run these before you report a change as done:

| Command | What it checks |
|---|---|
| `make check` | Rust fmt, clippy, tests, the `ts-rs` contract, the wasm32 typecheck, then TypeScript, Vitest, and ESLint (bootstraps dev WASM bindings if `web/src/wasm-pkg` is missing). |
| `make ts-bindings` | Regenerates `web/src/client/generated/core.ts` after a contract change. |
| `make wasm` | Builds the release WASM. Warns above `24.00 MiB` and fails above `24.50 MiB` (the Cloudflare Pages cap is `25 MiB`). CI runs the same gate on every push to `main` and release tag, and on PRs when `crates/`, `Cargo.toml`, `Cargo.lock`, `web/scripts/build-wasm.mjs`, or `.github/workflows/ci.yml` change. |
| `make front` | Builds `web/dist`. The native binary embeds it, so rebuild before native tests. |
| `make e2e` | Rebuilds the WASM, `web/dist`, and the debug `quire`, then runs Playwright against Browser WASM and Local Native. Local only: CI does not run it. |
| `make build` | Full build: WASM, Studio, and the release native binary. |

E2E tests fail on any uncaught page error or `console.error`. A test that causes one on purpose
declares it with `runtimeErrors.allow(/pattern/)` (see `web/e2e/test.ts`).
