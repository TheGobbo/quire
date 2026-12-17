# Agent Guide

This file is the always-loaded rule hub for coding and QA agents working on Quire. Read
[FOUNDATION.md](FOUNDATION.md) for the product, principles, and Decision Anchors. Deeper
reference docs live in `docs/`:

- [docs/LENSES.md](docs/LENSES.md): the multi-lens gradient-descent model, full `L1`..`L8` specs,
  automated ratchets, and how lenses evolve.
- [docs/CONVERGENCE.md](docs/CONVERGENCE.md): descent levels (`Level 0`..`Level 3` and seam
  clusters), fixed scorecard, scope discipline, oscillation stop rule, mid-loop rule freeze, and
  the exit gate.
- [docs/QA_PLAYBOOK.md](docs/QA_PLAYBOOK.md): live Playwright, browser, and MCP adversarial QA.

## Architecture Boundaries

Quire has three layers. Each change belongs in the layer that owns it.

1. **Headless Rust core.** `crates/quire-core` holds the domain model, shared safety policies,
   typesetting, diagnostics, and imposition. `crates/quire-import-epub` and `crates/quire-import-docx`
   turn EPUB and DOCX into the core's document model. None of them know about HTTP, the browser,
   or the UI.
2. **Typed contracts.** `QuireSession` with `CoreCommand` and `CoreOutput` owns command
   semantics. The CLI, HTTP, and MCP adapters route commands through `CoreCommand`; `quire-wasm`
   sends JSON commands through `execute_command`, binds binary transfers directly, and exports
   lightweight JSON helpers for core asset/font naming, validation, and quarantine rules so the
   single source of truth stays in Rust without TypeScript mirrors. `ts-rs` exports the shared
   `quire-core` DTOs to `web/src/client/generated/core.ts`, and `schemars` derives the MCP tool
   input schemas. Never edit the generated file by hand: change the Rust type and run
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
| `getCraftTelemetry()` | `runtime`, `compileState`, `volumeId` (`null` with no book), `pages`, `sheets`, `signatures`, `blanks`, `spineMm`, `shortTrailing`, `widows`, `imageWarnings`, `pageDirection`, `canvasView`, `dryRunSummary`, `hasUnsavedChanges`, `textDraftCount`, `activeSpreadPage`, `textScrollTop`, `lastToast`, and `lastError`. |
| `waitForCompile(timeoutMs)` | Resolve when the compile state is `ready` or `error`. On timeout it returns the current telemetry without throwing. |
| `auditLayout()` | One JSON report: `viewport`, `theme`, `locale`, `runtime`, `agentControls`, `clippedControls`, `horizontalOverflows`, `openDialogs` (modals and docked panels), `belowFoldControls`, `contrastIssues` (top modal only while one is open), `disabledParityIssues`, `overlappingControls`, `overlayOverlaps` (footers and `data-agent-watch` previews), `occludedControls`, `offCentreControls` (a label or icon group more than 1px off its control's centre), and `runtimeErrors`. |
| `clearRuntimeErrors()` | Empty the runtime error buffer that `auditLayout()` reports. |
| `tools` | JSON Schemas for `snapshot`, `query`, and `act`, for a model's tool list. |

`act()` calls component APIs without hit-testing, so pair it with `auditLayout().occludedControls`
or pointer clicks to check that a control can be reached. `waitForCompile()` waits for a full
compile to reach `ready` or `error`, never the `idle` state after an import. It reads the state
as it is now: a change that re-imposes after a short debounce still shows the earlier `ready`
until the timer fires, so confirm the result with a telemetry value that changed.

Steps inside `data-agent-confirm` need a person. The bridge refuses them by design.

## Quality Lenses & Coupled-Lens Impact

Treat every change as multi-objective descent across eight orthogonal lenses (full definitions
and ratchets in [docs/LENSES.md](docs/LENSES.md)). Never minimize one lens by regressing a
coupled one.

| Lens | Focus |
|---|---|
| **L1. Craft & Print Fidelity** | Domain math, EPUB/PDF/Typst/imposition accuracy, preview == exported PDF (`pdftotext`). |
| **L2. Architecture & Anti-Slop** | No AI Slop Manifesto, subtraction over addition, cohesion-first modularity, zero dead code or filler prose. |
| **L3. Contracts & Single Truth** | `ts-rs`/`schemars` parity, Mirror Rule, `QuireError.code`, `@ui-sdk/*` boundary, honest docs/CI/Makefile. |
| **L4. Runtime & Capability Parity** | Browser WASM == Local Native; EPUB (`can_typeset: true`) vs PDF (`can_typeset: false`) gated everywhere. |
| **L5. Security & Cross-OS Safety** | CRLF/MIME/Typst safety, POSIX + Windows path checks, panic session wrapper, loopback-only bind + Host/Origin guards, isolation. |
| **L6. UI Physics, Visual Grammar & Matrix** | `auditLayout()`, AA contrast, focus rings, tokens, consistent figure/dialog grammar, flicker-free interactions, 5 locales, desktop/compact/phone, Chromium full dual-runtime matrix + Firefox/WebKit smoke. |
| **L7. State & Sibling Symmetry** | Sibling Sweep, checked mutating returns, `projectGen`/seq race guards, `useDirtyState`, modal keyboard/drop guards. |
| **L8. Budgets & Performance** | `quire_wasm_bg.wasm <= 24.50 MiB`, 3,000-chapter linear scaling, bounded undo/files memory, deterministic E2E. |

### Coupled-Lens Impact Table

When your diff touches an area below, verify every listed lens before reporting done:

| Area touched | Coupled lenses & required checks |
|---|---|
| `crates/quire-core/`, `crates/quire-import-epub/`, `crates/quire-import-docx/` | **L1, L2, L3, L4, L8**: `make ts-bindings`, `coreParity`, WASM/Native + PDF parity, `make verify-imposition` if imposition/page-range changed (when Verus is installed), `make wasm` if deps or serde changed. |
| `crates/quire-cli/` (HTTP, MCP, bookshelf, files, assets) | **L3, L4, L5**: panic-isolated wrapper, loopback bind + Host/Origin guards, cross-OS path validator, `_meta.quire_error`, check `web/src/client/quire.worker.ts` parity. |
| `crates/quire-wasm/`, `web/src/client/` | **L3, L4, L8**: WASM/Native + PDF parity, structured `QuireError.code`, `make wasm` size budget. |
| `web/src/styles/`, `*.module.css`, `web/src/i18n/` | **L2, L6**: stress-test shared primitives in `/kitchen-sink` (`40-kitchen-sink.spec.ts`) before full sweeps, verify opposing extremes (`en`/`de`/`fr`, `390x844` + `1024x768` + `1366x768`, Light + Dark), prefer fluid wrapping and shared container rules over ad-hoc pixel breakpoints, tokens only, all registered catalogs. |
| Dialogs, panels, previews, `web/src/state/store/` | **L4, L6, L7**: Sibling Sweep, visual grammar & setting-to-preview causality (compare candidates in the real app on visual redesigns), `can_typeset` PDF gating, checked return values before toast/clear, `useDirtyState`, `projectGen`, `useStudioSelector`/`useStudioShallow`. |
| `.github/workflows/`, `Makefile`, `AGENTS.md`, `FOUNDATION.md`, `docs/` | **L3 + Decision Anchors**: check `git log -n 5 -- <file>` and [FOUNDATION.md §6](FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors) before reversing prior policy; never change rules mid-stabilization. |

## Engineering Rules & Hard Contracts

- **Decision Anchors & Convergence.** Before overturning an existing workflow, default, or
  tradeoff, check [FOUNDATION.md §6](FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors) and
  `git log`. For reviews, blind audits, or release stabilization loops, follow
  [docs/CONVERGENCE.md](docs/CONVERGENCE.md) (fixed `L1`..`L8` scorecard, `regression` vs
  `pre-existing`, finding class, oscillation stop rule, rule freeze, `0 Critical / 0 High` exit
  gate).
- **Sibling Sweep Rule (L7).** A bug in one dialog, store slice, or MCP tool is often in its
  siblings too. Check every sibling (including dialog save, cancel, Escape, and dirty guards) and
  fix or record each one.
- **Preview Fidelity Rule (L1).** A live preview in a dialog matches what the core outputs, or it
  says clearly that it is approximate. Mark preview regions with `data-agent-watch=""` so
  `auditLayout()` reports overlays that cover them.
- **Visual Grammar & Interactive Clarity Rule (L6).** Live previews explain what a setting does
  visually rather than repeating form numbers or static documentation. Sibling figures and dialogs
  share one visual grammar (flat paper surface, dotted baseline vs solid shifted ink, palette
  accents, explicit "Not to scale" cue when enlarged or compressed, consistent section headers, and
  click/hover binding to controls in the same dialog). Every dialog control tied to a preview
  either visibly updates the figure without fast-reply flicker or shows an inline reason why it has
  no effect. Decide a new or redesigned visual preview or layout pattern by comparing candidates
  inside the real app: build them on the dev polish page (`/polish`) or as variants for the in-app
  switcher (see [web/src/dev/polish/README.md](web/src/dev/polish/README.md)), with real components
  and tokens, never as a standalone copy of the app. A standalone HTML mock is only for a brand-new
  concept with no code to build on, and then it is one file that answers one question. Inspect
  Light and Dark across resting, stepped/extreme, and hovered states before handoff (see
  [docs/QA_PLAYBOOK.md](docs/QA_PLAYBOOK.md)).
- **Invariant-Over-Ball-of-Mud Test Rule (L2).** Test invariants: state-machine transitions,
  contract round trips, property/generalization generators, and layout grammar (see
  `web/e2e/13-ribbon-layout.spec.ts`). Do not mock large parts of the app to pin one output. Every
  bug fix states the invariant it restores and adds a generalized invariant or property test (or
  notes why none applies). Never put finding or round IDs in production comments or test names;
  name tests for the invariant they prove. A visual or animation change needs screenshots in Light
  and Dark before and after.
- **Explicit Policies & Observable Decisions (L1, L2, L3).** Hard safety limits belong in named
  core policy modules with a calibration note (corpus maximum and headroom), never duplicated as
  inline `MAX_*` constants across crates. Every heuristic normalization or migration decision
  (heading split level, boilerplate exclusion, positional pairing, font admission) must emit a
  structured decision record or warning rather than acting silently, paired with a simple,
  reversible control within `DA-09`..`DA-14`.
- **Style, Copy & Scope Discipline (L2, L6).** Write plain, factual prose without filler or
  em-dashes. Comments explain invariants the code cannot show. Colors come from
  `web/src/styles/tokens.css`. Every user-facing string (including units, `aria-label`, `title`,
  and shown core diagnostics) goes through all 5 catalogs in `web/src/i18n/locales/` (`en`,
  `pt-BR`, `es`, `fr`, `de`); consult [web/src/i18n/glossary.json](web/src/i18n/glossary.json)
  before adding or editing strings to match each locale's register and craft terms (enforced by
  `locales.test.ts`). Every new layer, dependency, control, or string must justify itself;
  defer needed work to [TODO.md](TODO.md) and new features to [docs/IDEAS.md](docs/IDEAS.md).
- **Cohesion-first modularization (L2).** Split a file or function when it bundles distinct
  responsibilities that hurt reading or maintenance, never to reach a line or byte count. Keep a
  large Rust integration suite as `tests/<suite>/main.rs` plus modules: one binary, one Typst
  link.
- **Frontend single-body & shared-kit rule (L2, L3, L6, L7).** Per `DA-10`, never fork business
  logic or state between desktop and phone layouts: desktop docks and phone sheets mount the same
  feature body inside a responsive shell. Shared patterns (drag-frame/handle interaction,
  fixed-height preview stages with corner pending spinners, single-flight dry-run helpers, focus and
  long-press tips, unified Escape ordering, and `ContractBounds` from `quire-core`) belong once in
  `web/src/ui/` (exercised in the Kitchen Sink) rather than copy-pasted across dialogs. When
  redesigning a screen, decompose it cleanly into cohesive feature modules instead of expanding a
  monolithic dialog file.
- **WASM size budget (L8).** `web/src/wasm-pkg/quire_wasm_bg.wasm` stays at or below `24.50 MiB`
  (`make wasm` warns above `24.00 MiB`; Cloudflare Pages cap is `25 MiB`). Run `make wasm` after
  a core dependency or serialization change. Do not add a second `serde_json` reader or formatter,
  or a crate the core can do without.
- **Mirror Rule (L3).** Do not add a TypeScript mirror of a core default, bound, grammar,
  validation rule, or asset-library policy: expose it from `quire-core` through the contract
  instead (`quire.worker.ts` calls core, never mirrors `quire-cli`). Restrict `// mirrors <rust
  path>` strictly to synchronous UI preview geometry needed for interactive frame rate, always
  paired with a behavioral parity test.
- **Backend HTTP & MCP contracts (L3, L5).** Every MCP error populates `_meta.quire_error`. Every
  MCP tool exposes one truthful required-field set (no flat bag-of-optionals hiding per-action
  validity behind runtime `reject_some` checks), advertises only fields valid on the active
  transport (no `path`/`output_path` over HTTP, no `upload_id` over stdio), uses standard field
  names (`output_path`, `combine_mode`, `bytes`, `download_url`), and stays within the `tools/list`
  byte ratchet. Every HTTP route that touches a session goes through one shared panic-isolated
  session wrapper. `quire serve` binds loopback only, validates loopback `Host`/`Origin` headers,
  and refuses host filesystem paths over HTTP. Core diagnostics never name a UI menu path or an
  adapter.
- **Frontend store & modal contracts (L7).** A mutating action called by a dialog or toast
  returns a boolean or result, and the caller reads it before clearing a draft or showing success.
  An async write scoped to a selection checks a captured sequence or generation; back async write
  and dialog-exit fixes with deterministic delayed and lost-reply tests on the real store. A
  guarded dialog uses the `useDirtyState` sync ref and the standard footer exit styling.
  Window-level `keydown` listeners return early while a `[role="dialog"], [role="alertdialog"]`
  is open, and window file drops return early over confirmation alerts or asset-upload dialogs.
  Subscribe to studio state via `useStudioSelector` or `useStudioShallow`, and never query
  `[data-testid=...]` in production runtime code (use refs or semantic `data-*` attributes).
- **Dead-code, CSS, i18n, and E2E floor (L2, L6, L8).** Zero `#[allow(dead_code)]` in production
  code, zero unused locale keys, zero unresolved CSS module keys, zero em-dashes in UI or CLI
  copy, a unique numeric prefix for each E2E spec, deterministic waits (no new
  `page.waitForTimeout` sleeps), and phone back-dismiss history waits: E2E tests that reload after
  closing or leaving a phone dialog wait for `expectBackLayerReleased` from `web/e2e/helpers.ts`
  so Chromium never drops a reload during `history.go(-1)`.
- **Commit messages.** Use Conventional Commits with comma-separated layer scopes,
  `<type>(<layer-scopes>): <lowercase imperative summary>` (scopes: `core`, `epub`, `docx`,
  `cli`, `wasm`, `web`, `docs`, `ci`), and never add model or agent trailers.

## Verification

Run these before you report a change as done:

| Command | What it checks |
|---|---|
| `make check` | Rust fmt, clippy, tests, the `ts-rs` contract, the wasm32 typecheck, then TypeScript, Vitest, ESLint, and maintenance script tests (bootstraps dev WASM bindings if `web/src/wasm-pkg` is missing). |
| `make ts-bindings` | Regenerates `web/src/client/generated/core.ts` after a contract change. |
| `make verify-imposition` | Optional Verus proof check over production page-range, packing, fold, and duplex Rust code (requires Verus; see `crates/quire-core/verification/README.md`). |
| `make wasm` | Builds the release WASM. Warns above `24.00 MiB` and fails above `24.50 MiB` (the Cloudflare Pages cap is `25 MiB`). CI runs the same gate on release tags and manual runs, and on PRs when `crates/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `web/scripts/build-wasm.mjs`, or `.github/workflows/ci.yml` change. |
| `make front` | Builds `web/dist`. The native binary embeds it, so rebuild before native tests. |
| `make e2e` | Rebuilds the WASM, `web/dist`, and the debug `quire`, then runs Playwright against Browser WASM and Local Native. Local only: CI does not run it. |
| `make build` | Full build: WASM, Studio, and the release native binary. |

E2E tests fail on any uncaught page error or `console.error`. A test that causes one on purpose
declares it with `runtimeErrors.allow(/pattern/)` (see `web/e2e/test.ts`).
