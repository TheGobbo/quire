# Quire Quality Lenses

This document defines the eight orthogonal quality lenses (`L1` through `L8`) that govern
architecture, implementation, code review, and QA in Quire. It pairs with
[FOUNDATION.md](../FOUNDATION.md) (product blueprint and Decision Anchors),
[AGENTS.md](../AGENTS.md) (always-loaded engineering rules and impact routing),
[docs/CONVERGENCE.md](CONVERGENCE.md) (multi-lens audit and stabilization protocol), and
[docs/QA_PLAYBOOK.md](QA_PLAYBOOK.md) (live browser and MCP QA probes).

## Why This Model Exists

Refining a codebase behaves like multi-objective gradient descent over a vector of loss functions
(`L1`..`L8`), not optimization of a single scalar score. Every major oscillation in Quire's
history came from one of four failure modes:

1. **Alternating single-lens sweeps with large steps.** Pushing hard on one axis with a broad
   change routinely pushes a coupled axis uphill. Fixing a French `1366x768` modal toast/layout
   regressed `390px` phone toast clearance; Local Native asset and font work drifted
   `httpClient.ts` and Browser WASM PDF craft-asset behavior.
2. **Rotating the lens late.** A loop that converges cleanly under functional and visual QA can
   still hide High-severity security, contract, or runtime-parity bugs when a fresh auditor
   applies a different lens.
3. **Moving the objective mid-descent.** Adding new prose rules to [AGENTS.md](../AGENTS.md)
   during a stabilization pass shifts the target underneath the loop and manufactures false
   regressions.
4. **Unanchored intentional tradeoffs.** When a deliberate product or ops choice (such as commit
   `188a8b7` disabling CI on `push: main`) is not pinned as a Decision Anchor, a cold auditor
   treats it as a defect and a later pass accidentally reverses it.

Conversely, every invariant promoted into a fast deterministic test inside `make check`
(`ts_bindings`, `coreParity.test.ts`, `locales.test.ts`, `cssModules.test.ts`,
`e2eHygiene.test.ts`, the `@ui-sdk/*` ESLint rule, and the `24.50 MiB` WASM budget gate) stopped
regressing permanently.

To converge cleanly without stepping on earlier wins, Quire separates four distinct roles:

| Optimization role | Quire mechanism | Where it lives |
|---|---|---|
| **Loss functions (`L1`..`L8`)** | Eight orthogonal quality axes to minimize together | This file (`docs/LENSES.md`) |
| **Barrier functions (ratchets)** | Fast deterministic tests that reject regressions mechanically | `make check`, `make wasm`, Playwright E2E |
| **Regularizer (Decision Anchors)** | Pinned intentional tradeoffs that agents must not reverse unasked | [FOUNDATION.md §6](../FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors) |
| **Optimizer (step schedule & exit gate)** | Coupled-lens checks, step-size decay, rule freeze, stopping rule | [docs/CONVERGENCE.md](CONVERGENCE.md) |

## The Eight Lenses

### L1. Craft & Print Fidelity

- **Minimizes:** Errors in domain math (page counts, signatures, creep, spine thickness, splits),
  EPUB/PDF import, Typst typesetting, vector imposition, `.quire` archives, and any mismatch
  between live previews (Spread, Text, Sheets) and exported Reading or Imposed PDFs.
- **Opposing tensions:** `L8` (rich typesetting/parsing vs WASM size and large-book speed) and
  `L2` (handling real-world malformed EPUBs/PDFs without special-case sprawl).
- **Automated ratchets:** `crates/quire-core/tests/*`, `crates/quire-import-epub/tests/*`,
  `crates/quire-import-docx/tests/*`, `make verify-imposition` (`crates/quire-core/verification/`,
  optional Verus proofs over production page-range, packing, fold, and duplex code; `f64` geometry
  and `lopdf` PDF rendering sit outside the proof boundary and stay guarded by independent PDF
  checks), generalization/property test suites (outline parity, round-trip, malformed XHTML
  conservation, Replace Source permutation invariants),
  `web/e2e/02-bookbinding-workflow.spec.ts`, `10-bindery-imposition-exports.spec.ts`,
  `17-text-inline-markup-align.spec.ts`.
- **Judgment surface:** Print Round-Trip verification (`pdftotext`, rendered glyph pixels, and
  byte-for-byte original PDF preservation on exported PDFs matching Spread and Text previews),
  observable assumptions (every lossy or heuristic normalization emits a structured decision record
  or warning rather than acting silently), real bookbinding visual inspection, and Preview Fidelity
  (`data-agent-watch=""`).

### L2. Architecture, Clean Design & Anti-Slop

- **Minimizes:** Violations of the [No AI Slop Manifesto](https://www.slopmanifesto.com/) and
  standard software design discipline: unjustified wrapper layers, speculative flags or settings,
  god files or functions bundling unrelated responsibilities, single-pass streaming flag soup where
  composable IR passes belong, hand-rolled duplicates of upstream parsers already in `Cargo.lock`,
  unobservable heuristics without a decision record or reversal control, prose reverse-parsers,
  finding-ID comments or test names, copy-pasted helpers, dead code, unused locale or CSS keys,
  non-idiomatic Rust/TS, and filler or em-dash prose.
- **Opposing tensions:** Short-term fixes for `L1`/`L5`/`L6` that bolt on special-case branches or
  extra abstractions instead of fixing the owning layer cleanly.
- **Automated ratchets:** `cargo clippy --workspace --all-targets -- -D warnings`, ESLint,
  `locales.test.ts` (zero unused keys), `cssModules.test.ts` (zero missing/dead module classes),
  Rust CLI zero-em-dash guardrail test, zero `#[allow(dead_code)]` in production code.
- **Judgment surface:** Cohesion-first modularization (split by responsibility, never by line
  count; keep Rust integration suites as `tests/<suite>/main.rs` plus modules), subtraction over
  addition, idiomatic design, and scope restraint (deferring extras to [TODO.md](../TODO.md)).

### L3. Single Source of Truth & Contracts

- **Minimizes:** Drift between declared truth and actual behavior across all boundaries:
  duplicated Rust/TS defaults or math, stale `ts-rs` DTOs or `schemars` MCP input schemas,
  message-regex error parsing instead of typed `QuireError.code`, `@ui-sdk/*` leaking outside
  `web/src/ui/`, core diagnostics naming UI menus or adapters, missing `_meta.quire_error`, and
  `Makefile`, CI, or doc claims contradicting what the repo actually runs.
- **Opposing tensions:** `L8` (fast local UI math mirrors vs pure core RPC round trips; any mirror
  kept for performance requires `// mirrors <rust path>` and a parity test).
- **Automated ratchets:** `ts_bindings` test, `web/src/client/coreParity.test.ts`,
  `crates/quire-cli/src/mcp/tests/{schema,contracts}.rs` (including transport-clean `tools/list`
  and byte-budget ceilings), `Cargo.lock` single-version dependency test, core safety-policy
  registry test, ESLint `no-restricted-imports` on `@ui-sdk/*`.
- **Judgment surface:** Layer ownership (headless core vs `QuireSession` contracts vs thin
  adapters, with zero TS mirrors of Rust validation or library rules), clean structured error
  propagation, truthful MCP schemas, and docs/workflow truthfulness.

### L4. Runtime & Capability Parity

- **Minimizes:** Behavioral divergence between **Browser WASM** and **Local Native**, and missing
  or inconsistent gating between **EPUB (`can_typeset: true`)** and **PDF (`can_typeset: false`)**
  across `quire-core`, `quire-cli` (HTTP/MCP), `quire-wasm` (`quire.worker.ts`), and Studio UI.
- **Opposing tensions:** Native-only host features (Bookshelf, persistent Local Assets, Local MCP)
  that must degrade cleanly in Browser Mode without leaking broken controls or half-wired states.
- **Automated ratchets:** Dual-runtime Playwright execution (`make e2e`),
  `web/e2e/05-runtime-parity.spec.ts`, `07-pdf-import.spec.ts`,
  `crates/quire-cli/src/mcp/tests/pdf.rs`, `web/src/client/{httpClient,wasmClient}.test.ts`.
- **Judgment surface:** Ensuring every new core capability, error code, asset rule, or PDF gate is
  implemented identically in both `quire-cli` and `quire-wasm`/`quire.worker.ts`.

### L5. Security, Isolation & Cross-OS Safety

- **Minimizes:** Response-header or markup injection (CRLF, MIME, Typst/HTML), path escapes on
  both POSIX and Windows (`:`, `\`, `..`, NTFS ADS, control characters), panic-induced session
  leaks, DNS-rebinding or cross-origin loopback requests, accidental non-loopback binds,
  cross-session data leakage, and zip/EPUB/HTTP resource exhaustion.
- **Opposing tensions:** Ergonomics on local HTTP/MCP workflows and permissive file imports.
- **Automated ratchets:** Single panic-isolated HTTP/MCP session wrapper, loopback-only bind
  validation and `Host`/`Origin` guard tests, shared path-segment validators with POSIX + Windows
  unit tests (`crates/quire-cli/src/assets/tests.rs`, `bookshelf.rs`), HTTP/1.1 parser and session
  isolation tests, EPUB/archive budget tests.
- **Judgment surface:** Charter 2 adversarial MCP/HTTP/malformed-input probing in
  [docs/QA_PLAYBOOK.md](QA_PLAYBOOK.md), release-profile reproduction before adding crash or abort
  guards (debug-only overflow panics must not reject valid inputs or bloat production code), and
  cross-OS path/process reasoning.

### L6. UI Physics, Visual Grammar & Surface Matrix

- **Minimizes:** Clipped controls, overlapping chrome, occluded targets, hidden below-fold
  conditional reveals, WCAG AA contrast failures, clipped focus rings, raw hex colors bypassing
  `web/src/styles/tokens.css`, untranslated or overflowing strings across
  `{Browser WASM, Local Native} x {light, dark} x {en, pt-BR, es, fr, de} x {1366x768, 1024x768, 760x700, 390x844}`
  on Chromium plus Firefox and WebKit smoke projects,
  inconsistent visual grammar across sibling figures or dialogs (paper surface, dotted baseline vs
  solid ink, stroke weights, section headers, off-palette fills), static documentation clutter
  inside live previews, silent no-op controls without an inline reason, settings detached from the
  preview they drive, and broken live-interaction physics (loading flicker on fast replies, coupled
  axis scaling, jarring layout animations, tips anchored far from the pointer).
- **Opposing tensions:** Compact desktop density vs long German/French/Portuguese strings vs phone
  (`390x844`) clearance; visual clarity vs packing every metric into a figure; fixing one corner of
  the matrix can break the opposite corner.
- **Automated ratchets:** `window.__quireAgent.auditLayout()` (including unfocused numeric input
  and dialog-prose overflow checks), `locales.test.ts`, `web/src/i18n/registry.ts` (single locale
  registry driving multi-language checks), `accents.test.ts`, `layoutAudit.test.ts`,
  `cssModules.test.ts`, `cssAnimations.test.ts`, `exaggeration.test.ts`,
  `web/e2e/08-layout-and-dialogs.spec.ts`, `10-bindery-imposition-exports.spec.ts`,
  `13-ribbon-layout.spec.ts`, `14-i18n-locale.spec.ts`, `15-focus-rings.spec.ts`,
  `18-mobile-phone-ux.spec.ts`, `40-kitchen-sink.spec.ts` (component workbench across registered
  locales, enlarged text sizes, and adaptive boundary widths).
- **Judgment surface:** Component workbench stress checks before full-app manual sweeps,
  preferring fluid layout and shared container rules over ad-hoc per-translation CSS breakpoints,
  mock-first HTML alignment before editing source on new or redesigned visual previews and layout
  patterns, Charter 1A/1B visual hierarchy critique and 4-state Light/Dark screenshot self-critique
  (resting, stepped/extreme/non-default palette, hover/focus, live transition), Firefox/WebKit
  rendering edges, and non-English bookbinding terminology.

### L7. State Integrity, Concurrency & Sibling Symmetry

- **Minimizes:** Async stale-write races (missing `projectGen` or selection staleness checks),
  silent unsaved data loss on dialog exit, unchecked mutating return values (clearing drafts or
  toasting success after a failed write), undo/redo corruption, keyboard/drop leaks over open
  modals, and behavioral asymmetry across sibling dialogs, store slices, or MCP tools.
- **Opposing tensions:** Responsive optimistic UI vs strict serialized state consistency.
- **Automated ratchets:** `web/src/state/store/studioStore.*.test.ts` (including controlled
  delayed-reply, failed-write, and lost-reply action sequences plus `expected_state_version` and
  detached-draft recovery checks), `web/e2e/06-craft-editors.spec.ts`,
  `11-dogfooding-craft-dialogs.spec.ts`, `12-close-coupling-sheets.spec.ts`, MCP undo/redo walk
  tests.
- **Judgment surface:** Sibling Sweep across all dialogs, slices, and MCP tools; dirty-form exit
  matrix (Close, X, Tab+Escape, Enter+Escape, backdrop click, focused Escape); core-owned history
  and lifecycle facts (no shadow JS undo stacks or unreachable recovery dead ends); user-visible
  decision records; verifying `useStudioSelector`/`useStudioShallow` usage and zero `[data-testid]`
  queries in production runtime code.

### L8. Resource, Bundle & Performance Budgets

- **Minimizes:** WASM binary growth past `24.50 MiB` (warn at `24.00 MiB`, Cloudflare Pages cap
  `25 MiB`), non-linear scaling on 3,000-chapter books, unbounded undo or file-store memory
  growth, duplicate heavy crates (such as a second `serde_json` parser/formatter), and flaky or
  sleep-based test suites.
- **Opposing tensions:** `L1`/`L2`/`L6` (new features, fonts, or dependencies adding binary weight
  or runtime latency).
- **Automated ratchets:** `make wasm` size gate (`web/scripts/build-wasm.mjs`), PR/release WASM
  size check in `.github/workflows/ci.yml`, the `Cargo.lock` tests in `crates/stubs/*` (each
  `[patch.crates-io]` stub still applies), `e2eHygiene.test.ts` (unique `NN-` prefixes, zero
  `waitForTimeout`), undo memory budget and EPUB O(n) word-budget tests.
- **Judgment surface:** Profiling large-book imports (`grand-chronicle.epub`, real multi-volume
  EPUBs) and scrutinizing any new Cargo or npm dependency before adding it.

## Evolving the Lenses Safely

The lens set is deliberately fixed during active work, but it can evolve as Quire encounters new
edge cases:

1. **Never mutate lenses mid-stabilization.** If an audit uncovers an unmodeled failure class,
   fix the concrete bug surgically and log the lens gap. Amend `docs/LENSES.md` or `AGENTS.md` in
   a separate commit between cycles.
2. **Push failures downward (prose to ratchet).** Whenever a real regression slips through a lens,
   prefer adding a fast automated check to `make check` (and listing it under that lens's
   automated ratchets) over adding another paragraph of prose.
3. **Sharpen before adding.** Prefer tightening an existing lens over creating `L9`. Add a new
   lens only when a genuinely orthogonal failure axis causes repeated regressions across multiple
   layers and cannot sit cleanly inside `L1`..`L8`.
