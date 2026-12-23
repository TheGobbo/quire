# QA Playbook

This handbook is for an agent doing adversarial QA on Quire. It is complete on its own: follow
it from top to bottom. The rules for code changes are in [AGENTS.md](../AGENTS.md), the eight
quality lenses are in [docs/LENSES.md](LENSES.md), and the multi-lens audit/stabilization
protocol is in [docs/CONVERGENCE.md](CONVERGENCE.md).

## Ground Rules

- **QA is read-only.** Never edit, format, or commit product code, tests, or docs during a QA
  run. Write every script, screenshot, and log under one scratch directory (`$QA` below).
- **Reproduce before you report.** Repeat each finding in a fresh browser context or a fresh
  MCP session. Report only what reproduces, and say how many tries it took.
- **Clean up by PID.** Record the PID of every process you start and stop it with `kill <pid>`.
  Never use `pkill -f` or `killall`: other agents and the E2E suite run the same binaries.
- **Free ports only.** Do not use the E2E ports `4173` and `7429` or the default `7420`.

## 1. Setup

Run from the repository root. Build first if `web/src/wasm-pkg`, `web/dist`, or
`target/debug/quire` is older than the code under test: refresh stale WASM first (`make wasm`, or
`QUIRE_WASM_PROFILE=dev QUIRE_WASM_SKIP_OPT=1 node web/scripts/build-wasm.mjs` for fast local
iteration), then run `make front && cargo build -p quire-cli`. The native binary embeds `web/dist`
when it is built, so rebuild it after every `make front`.

```bash
export REPO=$PWD WEB=$PWD/web QA=$(mktemp -d)
mkdir -p "$QA/corpus" "$QA/shots" "$QA/data"
free_port() { node -e "const s=require('net').createServer().listen(0,'127.0.0.1',()=>{console.log(s.address().port);s.close()})"; }

# Test corpus: novel-scale EPUB, illustrated EPUB with a figure caption, RTL EPUB, and a PDF.
(cd "$WEB" && node --input-type=module -e "
import { writeFileSync } from 'node:fs';
const f = await import('./e2e/fixtures.ts');
const out = process.argv[1];
writeFileSync(out + '/grand-chronicle.epub', f.loadGrandChronicleEpub());
writeFileSync(out + '/illustrated.epub', f.buildSampleEpub());
writeFileSync(out + '/rtl.epub', f.buildSampleEpub({ rtl: true }));
writeFileSync(out + '/sample.pdf', f.buildSamplePdf());
" "$QA/corpus")
cp "$WEB/public/samples/canterville-ghost.epub" "$QA/corpus/"
```

Importing `fixtures.ts` directly needs Node 22.6 or later (on 22.x, add
`--experimental-strip-types`). Also try any real EPUB or PDF you have on disk. Never commit one.

### Browser WASM

`pnpm preview` serves `web/dist`, but it forks `sh` and `vite`, so its PID does not own the
port. Start vite directly, with `exec` so `$!` is vite's own PID:

```bash
WEB_PORT=$(free_port)
(cd "$WEB" && exec node node_modules/vite/bin/vite.js preview --host 127.0.0.1 --port "$WEB_PORT" --strictPort > "$QA/web.log" 2>&1) &
WEB_PID=$!
WASM_URL=http://127.0.0.1:$WEB_PORT
```

### Local Native

```bash
NATIVE_PORT=$(free_port)
XDG_DATA_HOME="$QA/data" "$REPO/target/debug/quire" serve --host 127.0.0.1 --port "$NATIVE_PORT" > "$QA/native.log" 2>&1 &
NATIVE_PID=$!
NATIVE_URL=http://127.0.0.1:$NATIVE_PORT
for _ in $(seq 50); do curl -sf "$NATIVE_URL/health" > /dev/null && break; sleep 0.2; done
curl -sf "$NATIVE_URL/health" > /dev/null || { cat "$QA/native.log"; echo "native server did not start"; }
```

Use `target/release/quire` for timing and large-book checks. The temporary `XDG_DATA_HOME`
keeps the bookshelf, assets, and theme away from the user's real data.

For a suspected slowdown, run `make bench` on an idle machine before you write a timing script. It
times a generated 3,000-chapter book in both runtimes and compares with a recorded baseline. Never
run two timed builds at once.

### Keep state across shells

Each tool call may start a new shell. Save the variables once and source the file in every
later call:

```bash
cat > "$QA/env.sh" <<EOF
export REPO=$REPO WEB=$WEB QA=$QA
export WEB_PORT=$WEB_PORT WEB_PID=$WEB_PID WASM_URL=$WASM_URL
export NATIVE_PORT=$NATIVE_PORT NATIVE_PID=$NATIVE_PID NATIVE_URL=$NATIVE_URL
EOF
. "$QA/env.sh"
```

### Cleanup

```bash
kill "$WEB_PID" "$NATIVE_PID"
```

## 2. Driving the Studio

### Harness

Save as `$QA/harness.mjs` and copy it per probe. It loads Playwright from `web/node_modules`.

```js
import { createRequire } from 'node:module';
const { chromium } = createRequire(`${process.env.WEB}/package.json`)('@playwright/test');

const [base, theme = 'light', locale = 'en', width = 1366, height = 768] = process.argv.slice(2);
const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: +width, height: +height } });
await context.addInitScript(([t, l]) => {
  localStorage.setItem('quire.theme', t);
  localStorage.setItem('quire.locale', l);
}, [theme, locale]);
const page = await context.newPage();
page.on('pageerror', (e) => console.log('PAGEERROR', e.message));
page.on('console', (m) => m.type() === 'error' && console.log('CONSOLE', m.text(), m.location().url));
// On Local Native the tab holds one MCP session. Keep its id to check that the tab frees it.
let sessionId = null;
page.on('response', (r) => {
  const sid = r.headers()['mcp-session-id'];
  if (sid && new URL(r.url()).pathname === '/mcp') sessionId = sid;
});

await page.goto(`${base}/studio`);
await page.getByTestId('welcome-dropzone').waitFor();
await page.getByTestId('input-import-file').setInputFiles(`${process.env.QA}/corpus/illustrated.epub`);
await page.getByTestId('preview-svg-page-1').waitFor();

// Probe here.

// Close the tab as a person does: its `pagehide` sends a keepalive `DELETE /mcp` that frees the
// Local Native session. `close()` does not wait for the tab to go, and closing the browser can
// cut that request off, so wait until the server answers `404` for the session before closing it.
page.on('dialog', (d) => void d.accept());
const closed = page.waitForEvent('close');
await page.close({ runBeforeUnload: true });
await closed;
if (sessionId) {
  const ping = () => fetch(`${base}/mcp`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'Mcp-Session-Id': sessionId },
    body: '{"jsonrpc":"2.0","id":0,"method":"ping"}',
  });
  const deadline = Date.now() + 5_000;
  while ((await ping()).status !== 404) {
    if (Date.now() > deadline) { console.log('SESSION NOT RELEASED', sessionId); break; }
    await new Promise((r) => setTimeout(r, 50));
  }
}
await browser.close();
```

Run it with `WEB=$WEB QA=$QA node $QA/harness.mjs "$NATIVE_URL" dark pt-BR 1024 768`. A
`SESSION NOT RELEASED` line means the tab left its session loaded on the server. Browser WASM
has no server session, so the check is skipped there. PDF imports use the same
`input-import-file` input but never render `preview-svg-page-1`: wait for
`getCraftTelemetry().compileState === 'ready'` or the Sheets canvas.

An import shows a toast for about 4.5 seconds. Wait it out or dismiss it before you audit a
dialog footer.

One error is known and not a finding: the `404` for `/api/info` in Browser WASM (the runtime
probe).

### `window.__quireAgent` recipes

The bridge wraps `@ui-sdk/react/agent`. Refs like `c12` are stable while a component stays on
the page. Labels work as refs too, matched as whole words regardless of case and accents.
Labels follow the locale: the recipes below use `en` labels, so in a translated locale use its
label (from `web/src/i18n/locales/<locale>.json`, e.g. `pt-BR.json`) or a ref read from
`visibleSnapshot()`.

```js
// Visible components only, with their actions.
const controls = await page.evaluate(() => window.__quireAgent.visibleSnapshot());

// Find controls, including ones in closed tabs, closed sections, and closed selects. `query()`
// returns a promise. With `closed: true` it clicks through tabs and selects, so run it with no
// modal open: the bridge rejects it while one is.
const all = await page.evaluate(() => window.__quireAgent.query({ closed: true }));
const sizes = await page.evaluate(() => window.__quireAgent.query({ text: 'size', kind: 'number-input' }));

// Many steps in one call. Check `ok` and `error.step`. A pressed button's step waits for its
// work, so after `Typeset Full Book`, the book layout has settled.
const result = await page.evaluate(() => window.__quireAgent.act({ steps: [
  { ref: 'Size (pt)', action: 'setValue', args: [11] },
  { ref: 'Typeset Full Book', action: 'press' },
] }));

// A select in a dialog. `within` returns that one component with all its `items`, read without
// opening it, and `act()` picks one and closes the dialog.
await page.getByTestId('ribbon-page-paper').click();
const pageSizes = await page.evaluate(() => window.__quireAgent.query({ within: 'Page size' }));
await page.evaluate(() => window.__quireAgent.act({ steps: [
  { ref: 'Page size', action: 'setValue', args: ['trade'] },
  { ref: 'Close', action: 'press' },
] }));

// Record every change while you probe. Each change has `ref`, `component`, `label`, `key`
// (`value`, `open`, ...), `value`, `previous`, `reason`, and `source` (`agent`, `mouse`,
// `keyboard`, `touch`, `pen`, `virtual`, or `programmatic`).
await page.evaluate(() => {
  window.__qaChanges = [];
  window.__qaStop = window.__quireAgent.subscribe((c) => window.__qaChanges.push(c));
});
const changes = await page.evaluate(() => { window.__qaStop(); return window.__qaChanges; });

// Craft telemetry, and waiting for a compile to settle. `canvasView` is `spread`, `edit`
// (Text), or `imposed` (Sheets). `volumeId` is `null` until a book is open. The snapshot also
// has `hasUnsavedChanges`, `textDraftCount`, `activeSpreadPage` (the Spread view's left page, or
// its right page when the left slot is empty), and `textScrollTop` (`null` unless the Text view
// is on screen). `waitForCompile()` reads the state as it is now: after a change that re-imposes
// on a short debounce, the earlier `ready` is still showing, so compare a telemetry value that
// the change must move (`pages`, `sheets`, `signatures`) instead of trusting the first `ready`.
const telemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(60_000));

// Layout, contrast, disabled-state, overlay, and runtime-error report.
const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
await page.evaluate(() => window.__quireAgent.clearRuntimeErrors());
```

`auditLayout()` returns:

| Field | Meaning |
|---|---|
| `viewport`, `theme`, `locale`, `runtime` | Where the report was taken. |
| `agentControls` | `total` and `visible` agent components, and `unlabelledInteractive`: visible ones with actions but no accessible name. `snapshot()` lists at most 100 components, so on a long page `visible` counts only those. |
| `clippedControls` | Buttons, tabs, labels, and unfocused numeric inputs with a `reason`: `content` is wider than its box, `wrap` is a ribbon label on more than two lines, `viewport` is cut by the window edge. |
| `horizontalOverflows` | Toolbars, tab lists, plain prose paragraphs directly inside a dialog body, or the document (`testId: "document"`) that scroll or overflow sideways. A ribbon track scrolls by design and is never listed; `e2e/13-ribbon-layout.spec.ts` guards that no tab scrolls at 1366 and that a track that scrolls shows working arrows. The document never should. |
| `openDialogs` | Each open modal (`kind: "modal"`) including Proofing, and the docked Craft Inspector (`kind: "panel"`): `testId`, whether the body or an inner `overflow-y: auto` container scrolls, the bottom padding of the first one that scrolls, and whether its footer is fully on screen (`null` when it has none). |
| `belowFoldControls` | Enabled controls in the top modal, or in the docked Craft Inspector when no modal is open, that sit past the visible bottom of their clipping container. Each has `container` (`null` when the window edge clips it), `hiddenPx`, and `containerScrollable`. Footer and dismiss buttons are skipped. |
| `contrastIssues` | Text below WCAG AA (4.5, or 3 for large text), with both colors. With a modal open, only that modal is checked; otherwise the top bar, ribbon, status bar, left pane and Craft Inspector. Findings with the same `testId`, colors, and threshold merge into one entry with a `count`. Disabled and hidden text is skipped. |
| `disabledParityIssues` | Disabled controls that look enabled: full opacity and no `not-allowed` cursor. |
| `overlappingControls` | Pairs of controls in the top bar (`area: "top-bar"`) or the ribbon (`area: "ribbon"`) whose visible boxes intersect, with `overlapPx`. Disabled controls count. |
| `overlayOverlaps` | The tutorial strip (`tutorial-strip`), hover tip, or toast over an open modal's footer controls, its dismiss button, or a live preview marked `data-agent-watch` (`target`: `footer`, `dismiss`, or `watch`). `overlay` is the nearest `data-testid` at or above the overlay. |
| `occludedControls` | Enabled buttons and tabs whose center hit-tests to another element, with `coveredBy`. With a dialog open, only the top dialog's controls are checked. Controls scrolled out of their scroller are skipped. |
| `offCentreControls` | Buttons, tabs, and menu items that centre their content (flex or grid centring, or centred text) whose visible content sits more than 1px off the control's centre, with `dx` and `dy` in CSS pixels. Content is what paints: text cut by its overflow, icons, and boxes with their own background or border; an icon and its label count as one group, empty slots count for nothing, and a ribbon label counts as its two-line slot. |
| `runtimeErrors` | Uncaught errors and unhandled rejections since load or the last clear. |

Every finding carries `testId` (the nearest `data-testid` at or above the element), `tag`, and
`text`, so you can locate it with `page.getByTestId(...)`.

`occludedControls` tests only the center point. A control can still be partly covered, for
example top bar tabs over the title at narrow widths. Look at the screenshot for that.

### Bridge caveats

- `act()` calls component APIs and does no hit-testing, so a covered control still "works".
  To test clickability, use `auditLayout().occludedControls` or real `page.mouse` clicks.
- `query()` and `act()` are async. `await` them inside `page.evaluate`, or you read a pending
  promise.
- `query({ closed: true })` clicks closed tabs and selects open and shut, and each click fires
  `subscribe()` listeners. Behind a modal those clicks would close it and drop its edits, so the
  bridge rejects the call while a modal is open.
- Some openers depend on the canvas view. `btn-open-test-print` is on the Spread view toolbar,
  so it needs Spread view. Each working tab selects its canvas view: Impose Options opens from the
  Print tab, which switches the canvas to Sheets; Images opens from the Manuscript tab, which
  switches it to Text; Book Pages opens from the Design tab, which switches it to Spread.
- `waitForCompile()` resolves on `ready` or `error` only. The `idle` state right after an
  import never resolves it. On timeout it returns the current telemetry without throwing.
  It can also resolve too early: a setting change that re-imposes after a short debounce leaves
  the earlier `ready` in place until the timer fires.
- In the Text view, `setValue` creates a draft only. Press `Ctrl/Cmd+Enter` or Apply for the
  paragraph alone. File > Save and `Ctrl/Cmd+S` apply a valid focused paragraph and save the
  book to Browser Storage or the Local Bookshelf. Reopen it and verify the changed text.
  A requested `.quire` download leaves the save point unchanged.
- `setValue` on the structure tree (`QTree`) is a known gap. Click
  `getByRole('treeitem')` instead.

### Dialog and panel map

Proofing is one modal. Its test ID changes with the active tool. Use `btn-edit-open-rules`
to reveal collapsed rules. Skip a match or uncheck a chapter break, then try Escape, Cancel
and the backdrop. Keep editing must preserve the selection. During Apply, dismissal is disabled.

| Dialog or panel (`data-testid`) | Ribbon tab | Opener (`data-testid`) |
|---|---|---|
| `settings-dialog` | top bar | `btn-settings` |
| `command-palette` | top bar | `btn-command-palette` |
| `quit-confirm-dialog` | top bar (Local Native) | `btn-quit-native` |
| `bookshelf-dialog` | File | `ribbon-open-bookshelf` |
| `bookshelf-delete-confirm` | File | delete inside `bookshelf-dialog` |
| `assets-dialog` | File, Design, landing | `ribbon-manage-assets` (always enabled), `ribbon-design-fonts`, `welcome-library` (no book open), or `book-pages-manage-ornaments` (Book Pages > Ornament on Title, Divider, and End pages) |
| `assets-remove-inuse-confirm`, `assets-overwrite-confirm` | File | inside `assets-dialog` |
| `tutorial-confirm-dialog` | File | `ribbon-tutorial-book` (book open) |
| `tutorial-remove-dialog` | Landing, tutorial intro | `welcome-tutorial-remove` (tutorial in progress) or `tutorial-cancel` |
| `replace-book-confirm` | File, top bar | `ribbon-open-file`, `ribbon-close-book`, or `btn-close-book-home` (unsaved book) |
| `combine-import-dialog` (Combine Manuscripts) | File, landing | two or more files at once into `input-import-file` (landing or `ribbon-open-file`), or a drop |
| `welcome-format-guide` | landing (first visit) | `welcome-format-guide-toggle` |
| `replace-source-dialog` | File | `ribbon-replace-source` |
| `preset-dialog` (Style & Imposition Presets) | File, Design | `ribbon-style-presets` or `ribbon-design-style-presets` |
| `export-manuscript-dialog` (Export) | File | `ribbon-export` |
| `export-preflight-dialog` | File, Print | `ribbon-impose-download` (always), `export-format-reading_pdf` then `export-manuscript-submit` (when warnings exist) |
| `split-books-dialog` (Split into Books) | Manuscript | `ribbon-split-books` |
| `organize-dialog` | Manuscript | `ribbon-organize` |
| `group-nodes-dialog` | Manuscript | `organize-group` in Organize Chapters or `section-menu-group-{id}` |
| `rename-node-dialog` | Manuscript | `section-menu-edit-{id}` or `palette-item-rename-node` |
| `find-replace-dialog` (Proofing) | Manuscript | `ribbon-find-replace` or `proofing-tool-find` |
| `smart-typography-dialog` (Proofing) | Manuscript | `ribbon-smart-typography` or `proofing-tool-smart` |
| `split-chapters-panel` (Proofing) | Manuscript | `ribbon-split-chapters` or `proofing-tool-chapters` |
| `images-dialog` | Manuscript | `ribbon-open-images` (opens `image-inspect-lightbox` via `image-inspect-original`) |
| `images-replace-all-dialog` | Manuscript | inside `images-dialog` |
| `typeset-craft-dialog` (Book Options) | Design | `btn-more-typeset-options` |
| `page-design-dialog` (Book Pages) | Design | `ribbon-book-pages`, Book Options > Front & Back Matter > Book Pages (`book-options-customize-pages`), or `btn-customize-special-page` / `btn-customize-divider-page` on the canvas |
| `page-design-overwrite-confirm` | Design | inside `page-design-dialog` |
| `quarantined-font-remove-confirm`, `assets-quarantined-font-remove-confirm` | canvas, File | `btn-quarantined-font-remove` on `quarantined-font-banner`, or inside `assets-dialog` |
| `page-paper-dialog` (Page & Paper) | Design, Print | `ribbon-page-paper` or `ribbon-impose-page-paper` |
| `impose-options-dialog` | Print | `ribbon-impose-options`, or `ribbon-printer-options` (opens on Printer & duplex) |
| `signatures-dialog` | Print | `ribbon-signatures-map` |
| `test-print-dialog` | canvas | `btn-open-test-print` |

Steps inside `data-agent-confirm` (for example Quit Local Quire) are refused by design. Do not
report that as a bug.

## 3. Charter 1: Frontend UI, Physics, Visual, and Locale

Charter 1 has two tracks. Run both: 1A finds what a script can measure, 1B finds what only a
person reading the screen notices.

### Charter 1A: Mechanical Matrix & Structural Sweeps

Run the fast automated probes first (workbench + controlled store sequences), then run full-app
matrix sweeps on `{Browser WASM, Local Native} x {light, dark} x {en, pt-BR, es, fr, de} x
{1366x768, 1024x768, 760x700}`. Take `auditLayout()` after each step that changes the layout.

0. **Component workbench first (`/kitchen-sink`).** Before broad manual sweeps, run
   `web/e2e/40-kitchen-sink.spec.ts` to stress-test shared UI primitives (`QToolbar`, notices,
   dialogs, `QFilename`) across every locale in `web/src/i18n/registry.ts`, enlarged browser font
   sizes (such as `18px`), and adaptive boundary widths (just above and below what the controls
   measure), using URL-replayable cases to isolate failures fast.
1. **Audit sweep & real input outcomes.** For each ribbon tab (`ribbon-tab-file`, `-manuscript`,
   `-design`, `-print`) and each canvas view (Spread, Text, Sheets), and with each
   dialog and docked panel open, record `auditLayout()`. Read `overlappingControls`,
   `belowFoldControls`, and `contrastIssues` (with `count`) on every screen. Pair `auditLayout()`
   with physical checks that DOM audits can miss: real tap targets (`elementsFromPoint` / real
   clicks), visible unclipped label area after `Tab`, and held-key repeats (`Enter`, `Escape`,
   `Ctrl+K`). Compare the same screen across locales: non-English strings (especially German,
   French, Spanish, and pt-BR) are longer and clip first.
2. **Untranslated strings.** Take the same screen in `en` and each translated locale and diff the visible
   text, `aria-label`, and `title` values. A string that is the same in both is a likely English
   leak. Check it against `web/src/i18n/locales/<locale>.json` before you report it.

   ```js
   const strings = () => page.evaluate(() => {
     const out = new Set();
     for (const el of document.querySelectorAll('body *')) {
       if (!el.checkVisibility()) continue;
       for (const n of el.childNodes) if (n.nodeType === 3 && n.textContent.trim()) out.add(n.textContent.trim());
       for (const a of ['aria-label', 'title']) if (el.getAttribute(a)) out.add(el.getAttribute(a));
     }
     return [...out];
   });
   // Run once per locale on the same screen, then:
   const leaks = enStrings.filter((s) => ptStrings.includes(s) && /[a-z]{3}/i.test(s));
   ```
3. **Dirty-form exit matrix.** Open each dialog, change a field, then leave it each of these
   ways: Close, the X dismiss button, `Tab` then Escape, `Enter` then Escape, a backdrop click,
   and Escape while the field still has focus. For non-modal panels, also switch the selected
   item in the tree or list behind it. Record for every cell whether unsaved input is kept,
   discarded with a prompt, or lost silently. A guard that works in one dialog and not its
   sibling is a finding.
4. **Mid-animation frames.** Slow animations down through CDP so transitions (dialog open and
   close, ribbon collapse, tutorial step changes, sheet flips) can be captured mid-way:

   ```js
   const cdp = await page.context().newCDPSession(page);
   await cdp.send('Animation.enable');
   await cdp.send('Animation.setPlaybackRate', { playbackRate: 0.1 });
   ```

   Take screenshots a few frames into each transition. Look for content that jumps, flashes the
   wrong theme, or draws outside its box.
5. **Hover-revealed controls.** Move the real pointer with `page.mouse.move(x, y, { steps: 20 })`
   along a path across the tree, the canvas, and the ribbon. Do not use `hover()` alone: it
   jumps. Check that controls appear and hide on enter and leave, that hover tips stay inside the
   viewport, and that no tip stays behind after the pointer leaves.
6. **Import corpus and PDF gating.** Import every file from `$QA/corpus`. For `rtl.epub` check
   the page direction is `rtl` while the UI chrome stays LTR. For `sample.pdf` check that
   EPUB-only controls are disabled and look disabled.
7. **Theme and locale switches at runtime.** Switch theme and language from Settings while a
   book is open and a dialog is up. Nothing should keep the old colors or old strings.
8. **Controlled async & lost-reply sequences.** Exercise delayed saves, out-of-order responses,
   and failed writes versus succeeded writes whose reply was lost directly against the real
   Zustand store (`studioStore.*.test.ts`) or by holding native HTTP/worker replies, then verify
   the saved `.quire` archive and Undo/Redo agree with the UI.

### Charter 1B: Bookbinder Persona Journeys, Unconditional Vision Critic & Print Round-Trip

Work as a bookbinder making a real book. Look at a screenshot of every key state, whether or
not a script flagged it: the landing page, the download page, each Studio ribbon tab, each open
dialog, each tutorial step, and each of these again in dark and translated locales (`pt-BR`, `es`,
`fr`, `de`). Read each screenshot for overlap, clipping, wrong or untranslated text, stale
previews, and anything a bookbinder would not trust.

1. **Cross-route entry and continuity.** Go `/` to `/download` to `/studio`. Set the theme and
   locale on one route and check every later route keeps them. Check the back link and the logo
   on each route go where a person expects.
2. **Tutorial end to end.** Start it from the landing or `/studio?tutorial=1` and run all eight
   steps to the finish card (`tutorial-finish`). Check each form: the rail (`tutorial-dock`), the
   phone dock, the pinned card above the Craft Inspector at 1280px and up (`tutorial-pin`), and
   the one-line strip (`tutorial-strip`) layered at the foot of an open dialog. The first two
   cards should keep page turns and keyboard shortcuts out of the book. Check the step count
   throughout. The guide shows only the current task: one instruction that names the ringed
   control by its own label. Use Show me where to locate it, then use the control itself.
   In the `edit` step find PIZZA in the first sentence on Spread, discard a mistaken edit in Text and
   apply just the deletion. In the `quotes` step compare the real quotes before and after Smart
   Typography, then return to Spread. Each change waits for Next. Go Back and check that the
   guide shows the applied edit as done without repeating it and that Back never changes the
   book. On a finished step that changed the book, Repeat step (`tutorial-redo-step`) undoes
   every change since that step began, with one notice, and starts the step again; Redo in the
   top bar brings the changes back. With a text draft waiting, Repeat step asks for the draft
   first. The sample opens with widow protection off and nothing to undo. In the `inspect` step open the
   Inspector, find a real widow and orphan on one spread, replay the marks, turn protection on
   and compile. The result names the pages and the same spread stays in view. On a copy that
   already has protection on, the guide asks to turn it off only to show the lines. Verify the
   marks never enter print output. Press Next to start the `endings` step. Check
   the short chapter endings and preview the spacing changes. After Tighten spacing, verify
   that Chapter Overrides opens, the affected rows come into view and the values match the
   preview. Compare the before and after counts with the Inspector. On a short phone, check
   that no notice covers the highlighted rows. Choose Tune for the other chapter. Check that
   the editor and the canvas both follow that chapter without changing the saved values.
   Next and Back must offer the saved overrides again without claiming a new adjustment.
   In the `impose` step find the printed sewing marks at
   fit zoom. The fold guide should clear that face until Next and respect the Guides setting
   afterwards. In the `export` step search for PDF. Choose the reading PDF first and follow the ring back
   to Search. Choose Print Sheets PDF and cancel the notes. Confirm the guide still asks
   for the download. Retry, inspect the downloaded PDF and check that the finish waits for
   Next. Repeat by downloading directly from the ribbon, then by skipping the download. The
   finish should mention a PDF only when one was downloaded. Hold Enter on Next and verify
   it cannot also skip a step.
   Try both finish choices and return from a cancelled close. Cancel a fresh lesson
   and remove a paused one. An empty shelf offers both Open File and the tutorial again.
   Leave a removal confirmation open in a second tab. Finish the lesson or replace the sample's
   source in the first tab, then confirm in the second. Check the warning and reopen the saved
   book to verify its contents. Use a disposable test manuscript.
   Close the guide mid-way and reopen it from the top-bar toggle (`btn-tutorial`). Repeat with
   Skip step (`tutorial-next`) during pending work. Check the dock, strip, ring and notices stay
   clear of the target control and any live preview (`overlayOverlaps` with `target: "watch"`).
3. **Illustrated captioned book and the Print Round-Trip Rule.** Import `illustrated.epub`.
   Open Images, read the figure caption, edit it, and save. Check the new caption in the Spread
   preview and in the Text view. Then export the Reading PDF (File > Export > Reading PDF) and run
   `pdftotext "$QA/reading.pdf" -` on it: the exported text must match what the UI shows, with
   no duplicated or stale text. For font, artwork, or PDF-preservation changes, also compare
   rendered page images (plain `pdftotext` misses substituted font shapes) and confirm original
   imported PDF bytes survive `.quire` save/reopen intact. A preview that disagrees with the PDF
   is a finding even when both look fine alone. In the same session:
   - Scroll deep into a long chapter of `grand-chronicle.epub` in each view, switch views and
     back, and check the reading position is kept (`getCraftTelemetry().textScrollTop` and
     `activeSpreadPage`).
   - Zoom the Spread view on a single page and on a double spread.
   - Open Book Pages from Book Options > Front & Back Matter and press Escape once: only the
     inner dialog closes.
   - Page through a long chapter to the end and back, make several Text view edits, undo them
     all, redo them all, and check the text and page count after each step.
4. **Conditional reveals near dialog bottoms.** At `1024x768` and `760x700`, open Impose
   Options and Book Options. Record `belowFoldControls`, change a setting that reveals more
   controls near the bottom (Impose Options > Sewing station marks, Book Options > Table of
   Contents, and similar), and record it again. Take a screenshot each time. A revealed control
   that appears out of sight with no cue to scroll is a finding.
5. **Craft health and diagnostic consistency.** Compare the status bar warning or clean count
   with the Craft Inspector and with the Images and Illustrations thresholds and labels. Every
   place that counts the same thing must give the same number and use the same words.
6. **Visual Hierarchy Critique (from screenshots).** Inspect every dialog and docked panel in
   Light and Dark screenshots for clear visual hierarchy (dialog title > section header > field
   label > helper hint), spacing rhythm, and scannability. Flag cases where distinct levels look
   visually identical.
7. **Workflow Dead-End Check.** For every warning, diagnostic, or recovery state Quire shows
   (including Browser Mode storage-full recovery without closing the active book, ambiguous Replace
   Source rows, and import structure summaries), verify the user has a clear, actionable path to
   resolve it inside or out of the app rather than hitting a dead end.
8. **Four-State Visual Grammar & Interactive Clarity Check (on visual or preview changes).**
   Before handing off a new or redesigned visual surface, capture and personally inspect Light and
   Dark screenshots at `1366x768` and `390x844` across four states:
   - **Resting:** every primary tab or mode of the surface (never skip the main tab).
   - **Stepped / extreme / non-default palette:** `+1` step, max value, tightest fold (Sextodecimo),
     and a non-default accent preset (such as Ochre or Indigo).
   - **Hover / focus:** pointer over linked figure parts and focus on form fields (verify tips sit
     near the pointer and focus rings stay clean).
   - **Live transition:** step a numeric control and inspect intermediate frames (verify no
     fast-reply dimming flicker, decoupled X/Y scaling, and instant swap rather than awkward
     rotation on layout changes).
   Also verify setting-to-preview causality: every preview-linked dialog control either visibly
   updates the figure or shows an inline reason why it has no effect, and no dialog figure depends
   on a control missing from that dialog.

## 4. Charter 2: Backend MCP, HTTP, and Core

Start a fresh native server for this charter (the Setup section) and talk to it directly.

```bash
mcp() { curl -s -X POST "$NATIVE_URL/mcp" -H 'Content-Type: application/json' ${SID:+-H "Mcp-Session-Id: $SID"} -d "$1"; }
SID=$(curl -s -D - -o /dev/null -X POST "$NATIVE_URL/mcp" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"qa","version":"0"}}}' \
  | awk 'tolower($1)=="mcp-session-id:"{print $2}' | tr -d '\r')
mcp '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' > "$QA/tools.json"
UPLOAD=$(curl -s -X POST -H "Mcp-Session-Id: $SID" --data-binary @"$QA/corpus/illustrated.epub" "$NATIVE_URL/api/upload?filename=illustrated.epub")
mcp "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"import_source\",\"arguments\":{\"upload_id\":$(echo "$UPLOAD" | node -pe 'JSON.stringify(JSON.parse(require("fs").readFileSync(0)).upload_id)')}}}"
```

For stdio, pipe one JSON-RPC message per line into `"$REPO/target/debug/quire" mcp`.

1. **Every tool, from the live list.** Iterate every tool returned in `tools.json` (read the live
   list; never assume a fixed count). Verify that HTTP `tools/list` advertises zero host-path
   fields and stdio `tools/list` advertises zero `upload_id` fields. For each tool, call it with:
   valid arguments from its schema, no arguments, `null` for each field, the wrong type for each
   field, unknown keys, and boundary numbers (0, -1, the schema min and max, one past them, very
   large, fractional). Expect a clear error that names the field, never a panic, a hang, or a
   dropped connection.
2. **PDF gating.** Import `sample.pdf` and call every tool that only makes sense for an EPUB
   (text edits, typography, chapter previews). Each must refuse with a clear message, and the
   UI must agree (compare with `getCraftTelemetry()` and the disabled ribbon tabs).
3. **Malformed inputs.** Truncate, corrupt, and empty each corpus file, rename an EPUB to
   `.pdf` and the reverse, send a zip bomb sized within reason, and craft `.quire` archives with
   missing or extra entries. Import each over MCP and through the UI.
4. **HTTP/1.1 parser edges.** Use raw sockets (`node -e` with `net.connect`) to send: no
   `Content-Length`, a wrong `Content-Length`, `Transfer-Encoding: chunked`, duplicate headers,
   a huge header, CR or LF inside `Mcp-Session-Id`, a lowercase method, `HTTP/1.0`, two
   pipelined requests, and a request that stops halfway. The server must answer or close
   cleanly and stay up for the next client. Send `Host: 127.0.0.1:<port>` (or `localhost:<port>` /
   `[::1]:<port>`): any non-loopback Host or mismatched port gets `403` from the DNS-rebinding
   guard before dispatch.
   Also open half-finished requests up to the connection cap (32) and one past it: the extra one
   must be refused, and the server must recover once they close.
5. **Loopback bind & HTTP path guards.** Verify `quire serve --host 0.0.0.0`, `--host ::`, and a
   LAN IP exit immediately with an error before binding. Over HTTP, host file paths (`path`,
   `output_path`) must be refused, and requests with non-loopback `Host` or `Origin`
   headers must return `403`.
6. **Undo/redo walks.** From a fresh import, apply 20 to 50 random mutating calls, saving
   `inspect_structure` and `get_volume_settings` after each. Undo all of them and compare with
   the start, then redo all and compare with the end. Interleave failed calls: a call that
   errors must not add an undo step.
7. **Session isolation.** Open two sessions, import different books, and mutate both at once.
   Neither may see the other's book, undo stack, uploads, or traces. Then open more sessions with
   loaded projects than the session pool limit (32) and check the 503 error names the limit (empty
   sessions with no loaded project are evicted silently).

During fuzzing (step 1) and isolation probes, close each probe session with `DELETE /mcp` and
its `Mcp-Session-Id` so you do not hit the session cap by accident.

8. **Font scale and differential safety.** Test both large real-world color fonts (`Noto Color
   Emoji` scale) and crafted malformed fonts in a release build (`target/release/quire`): valid
   real-world fonts must pass cleanly within latency budgets, and malformed fonts must return a
   structured error rather than panicking or aborting.

## 5. Report

Before you report, retry each finding in a fresh context or session and vary the input along at
least three axes to locate the **failure class boundary** (not just one example). Drop what does
not reproduce. For crash, panic, or abort findings, always verify and state the build profile
(`debug` vs `release`).

Write one report, findings ordered by severity:

- **Critical:** data loss, a crash, a hang, or output that would print wrong.
- **High:** a broken workflow, a WASM and Native mismatch, or a missing guard.
- **Medium:** wrong layout, contrast, or locale text that still works.
- **Low:** polish.

Each finding has:

```text
### [Severity] Short title
Lens: L1..L8 (primary, plus any coupled lens)
Origin: regression (since <base-sha>) | pre-existing
Class: violated invariant or input-grammar boundary
Build profile: release | debug (required for crash/abort findings)
Runtime / theme / locale / viewport: Local Native / dark / pt-BR / 1024x768
Steps: numbered, from a fresh /studio load or a fresh MCP session
Expected:
Actual:
Evidence: payload, response, auditLayout() excerpt, or $QA/shots/<file>.png
Siblings: the other dialogs, slices, or tools with the same pattern, checked or not
Reproduced: 3/3
```

End with what you could not test and why.
