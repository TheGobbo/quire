# Multi-Lens Convergence Protocol

This runbook governs multi-lens code reviews, large cross-cutting feature hardening, blind audits,
and pre-release stabilization loops in Quire. Its objective functions live in
[docs/LENSES.md](LENSES.md), its pinned intentional tradeoffs live in
[FOUNDATION.md §6](../FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors), and live browser
and MCP probing recipes live in [docs/QA_PLAYBOOK.md](QA_PLAYBOOK.md).

## 1. Descent Levels

Match verification depth and agent topology to the size of the change. Avoid both one-agent-per-lens
sprawl (8x duplicate reads that miss cross-lens seams) and running full blind ensembles on small
edits:

| Level | Name | Agent topology | When to use |
|---|---|---|---|
| **Level 0** | **Local Step** | **1 agent** (the implementer): runs `make check` (plus `make wasm` if deps/serde changed) and checks only the [AGENTS.md](../AGENTS.md#coupled-lens-impact-table) rows for touched files. | Small bugfixes, doc edits, isolated single-layer work. |
| **Level 1** | **Diff Cross-Lens Review** | **1 fresh read-only reviewer** (independent, without the implementer's context) scoring `L1`..`L8` strictly scoped to `<base>..HEAD` and coupled surfaces. | Normal features, refactors, adding a new automated ratchet, PR reviews. |
| **Level 2** | **Clustered Multi-Lens Audit** | **3 parallel read-only specialists** grouped by coupled seams (below), followed by scoped fixes and oscillation checks to the exit gate. | Major multi-layer features, post-refactor hardening, milestone health sweeps. |
| **Level 3** | **Full Blind Release Convergence** | **2 independent full-repo blind auditors** (zero prior history or scores, each scoring `L1`..`L8`) -> reconcile (`regression` vs `pre-existing` + Decision Anchors) -> fix cycle with oscillation stop rule -> fresh blind re-check until the exit gate clears. | Pre-release certification or major CalVer milestones. |

### Level 2 Seam Clusters (also runnable individually)

Between Level 1 and Level 2, you can invoke a single cluster after touching its area:

- **Cluster A (`L1, L2, L3, L8`): Core, Contracts & Budgets.** `crates/quire-core/`,
  `crates/quire-import-epub/`, `ts-rs`/`schemars`/Mirror Rule, architecture & Manifesto restraint,
  WASM/memory/performance budgets, `Makefile`/CI/doc accuracy.
- **Cluster B (`L4, L5`): Security, Runtime & Capability Parity.** `crates/quire-cli/` (HTTP,
  MCP, bookshelf, files, assets), `crates/quire-wasm/`, `web/src/client/` (`quire.worker.ts`,
  `httpClient.ts`, `wasmClient.ts`), cross-OS paths, loopback/isolation, EPUB vs PDF gating, and live
  Charter 2 probes.
- **Cluster C (`L6, L7`): UI Physics, Matrix & State Symmetry.** `web/src/features/`,
  `web/src/state/store/`, `web/src/styles/`, `web/src/i18n/`, Kitchen Sink workbench stress checks
  (`web/e2e/40-kitchen-sink.spec.ts`), live Charter 1A/1B Playwright + `auditLayout()` across
  locales/themes/viewports/browsers, dirty-form exits, async races, and sibling symmetry.

When running parallel specialists, keep write lanes disjoint (at most 1-2 implementers touching
non-overlapping files on one build directory) while remaining specialists run read-only independent
verification (PDF/archive checks, delayed-save replays, keyboard and accessibility probes).

## 2. Fixed Scorecard and Finding Classification

Every audit or review report scores the same eight lenses (`L1`..`L8`, `0` to `10`) and summarizes
counts by severity (`Critical`, `High`, `Medium`, `Low`, matching
[docs/QA_PLAYBOOK.md §5](QA_PLAYBOOK.md#5-report)).

Every concrete finding must record five fields:

1. **Lens:** One primary lens (`L1`..`L8`), plus any coupled lens affected.
2. **Severity:** `Critical`, `High`, `Medium`, or `Low`.
3. **Origin:** `regression (since <base-sha>)` or `pre-existing`.
4. **Class:** The underlying violated invariant or failure class (not just the single repro shape).
5. **Decision-Anchor check:** Confirm the behavior is not an intentional tradeoff listed in
   [FOUNDATION.md §6](../FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors) or recent
   `git log -n 5 -- <file>`. Intentional anchors are not bugs and require explicit user approval
   to change.

## 3. Scope Discipline & Oscillation Stop Rule

Match fix scope to the actual cause instead of blindly banning structural repairs late in a cycle:

- **Phase A (Feature, Refactor, or Round 1 fixes):** Structural fixes and broader cleanups are
  allowed, provided they pass all automated ratchets (`make check`, `make wasm`) and every coupled
  lens in `AGENTS.md`.
- **Phase B (Stabilization, Round 2+):** Keep fixes strictly scoped to:
  - `Critical` and `High` findings,
  - verified `regression` findings introduced in the current cycle, and
  - tight security or parity bugs.
  Prefer small, surgical diffs for isolated defects, **but never forbid a structural root-cause
  fix** when a finding exposes a broken representation, duplicated parser, or brittle heuristic.
- **Oscillation Stop Rule (Circuit-Breaker):** If the same module family receives a **second
  finding within a cycle**, or if a finding is a **fix to a prior fix**, STOP patching that module
  immediately. Escalate to a read-only architectural design pass to fix the representation, policy
  boundary, or user-autonomy surface before writing another conditional branch, and replace
  example-pinned tests with a generalized invariant/property suite covering the whole class.
- Never bundle unrelated style rewrites or speculative features into Phase B. Log deferred
  pre-existing `Medium` and `Low` items in [TODO.md](../TODO.md) with short repro steps instead of
  growing the stabilization diff.
- **Commit batching & discovery freeze:** Commit verified fixes in small atomic chunks rather than
  accumulating dozens of uncommitted files across parallel streams. Once every target surface has
  had a focused pass, freeze new exploratory discovery: fix only remaining `Critical`/`High` and
  verified `regression` findings, record deferred `Medium`/`Low` items in [TODO.md](../TODO.md),
  and run one unmodified full integrated gate before applying any final patches.

## 4. Mid-Loop Rule Freeze

Do not tighten or add prose rules in [AGENTS.md](../AGENTS.md) or [docs/LENSES.md](LENSES.md)
while a stabilization loop is running. Changing the loss function mid-descent manufactures fake
regressions and prevents convergence.

If an audit reveals a missing guardrail, fix the concrete bug now, finish the loop, and promote
the guardrail (ideally as an automated ratchet test) in its own commit between cycles.

## 5. Clean Exit Gate

Stop the loop and report readiness as soon as all five conditions hold:

1. `0 Critical` and `0 High` findings remain across `L1`..`L8`.
2. Zero lenses regressed relative to the cycle baseline, verified by `make check`, `make wasm`
   (under `24.50 MiB`), and targeted or full dual-runtime Playwright E2E covering every touched
   surface.
3. No Decision Anchor in [FOUNDATION.md §6](../FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors)
   was inadvertently overturned.
4. **Anti-overfitting check:** No fix in the cycle introduced silent heuristics without a decision
   record, uncalibrated magic caps, finding-ID comments/test names, or single-example repro tests
   where a class invariant test belongs.
5. Any deferred pre-existing `Medium`/`Low` findings are recorded cleanly in [TODO.md](../TODO.md).

Do not keep looping to chase `0 Medium` from cold auditors once the exit gate is green.

## 6. Post-Cycle Ratchet Promotion

After closing a cycle (outside the frozen stabilization loop), review every `High` finding or
regression that escaped initial verification and ask whether it can be turned into a fast
deterministic test in `make check` or a compact Playwright smoke check. If yes, add the ratchet
and register it under the owning lens in [docs/LENSES.md](LENSES.md).
