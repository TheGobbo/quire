import { readFile } from 'node:fs/promises';
import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { whilePending } from './pendingOperation';
import {
  applyPreviewedEndings,
  inspectOtherChapter,
  closeTutorialGuide,
  exerciseWidows,
  turnOnWidowGuard,
  expectRingOn,
  expectTutorialStepDone,
  expectValidPdfBuffer,
  readDownloadBuffer,
  startTutorialFromWelcome,
  TUTORIAL_GUIDE_SURFACES,
  TUTORIAL_STEP_COUNT,
  openTab,
} from './helpers';

const SAMPLE_EPUB = buildSampleEpub();

/** `SAMPLE_MANIFEST.markerText`: the words the tutorial asks the learner to delete from Chapter I. */
const MARKER_TEXT = 'PIZZA';
/** `SAMPLE_MANIFEST.expected` for the tutorial book, as the telemetry attributes print them. */
const SAMPLE = {
  totalPages: '32',
  totalSheets: '8',
  shortTrailing: '2',
  imageWarnings: 4,
  centerfoldSheet: '4',
  /** Imposed PDF pages: 8 sheets, front and back. */
  imposedPdfPages: 16,
};

async function expectInside(inner: Locator, outer: Locator) {
  const a = await inner.boundingBox();
  const b = await outer.boundingBox();
  expect(a && b).toBeTruthy();
  expect(a!.x).toBeGreaterThanOrEqual(b!.x - 1);
  expect(a!.y).toBeGreaterThanOrEqual(b!.y - 1);
  expect(a!.x + a!.width).toBeLessThanOrEqual(b!.x + b!.width + 1);
  expect(a!.y + a!.height).toBeLessThanOrEqual(b!.y + b!.height + 1);
}

/**
 * Waits until `locator` keeps one box for three animation frames, however long they take: a slow
 * machine waits longer instead of measuring a layout that is still moving.
 */
async function settleBox(locator: Locator) {
  await locator.evaluate((el) => new Promise<void>((resolve) => {
    let last = '';
    let still = 0;
    const frame = () => {
      const { x, y, width, height } = el.getBoundingClientRect();
      const box = [x, y, width, height].join(' ');
      still = box === last ? still + 1 : 0;
      last = box;
      if (still === 3) resolve();
      else requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  }));
}

async function bootStudio(page: Page) {
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

/** Tutorial book open from the bookshelf's tutorial card at `viewport`, the guide on its first step. */
async function openTutorialBook(page: Page, viewport: { width: number; height: number }) {
  await page.setViewportSize(viewport);
  await bootStudio(page);
  await startTutorialFromWelcome(page);
  await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost', { timeout: 40_000 });
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
}

/** A held Enter must not activate the action that replaces Next. */
async function acknowledgeWithHeldEnter(page: Page) {
  await page.getByTestId('tutorial-next').focus();
  await page.keyboard.down('Enter');
  await page.keyboard.down('Enter');
  await page.keyboard.up('Enter');
}

interface LayoutAudit {
  clippedControls: Array<{ testId: string | null }>;
  overlappingControls: unknown[];
  occludedControls: Array<{ testId: string | null; coveredBy?: { testId: string | null } | null }>;
  horizontalOverflows: Array<{ testId: string | null }>;
}

/** `auditLayout()` settles at zero clipped, overlapping, occluded and overflowing controls. */
async function expectLayoutClean(page: Page, where: string) {
  await expect
    .poll(
      async () => {
        const report = await page.evaluate(() =>
          (window as unknown as { __quireAgent: { auditLayout: () => LayoutAudit } }).__quireAgent.auditLayout(),
        );
        return {
          clipped: report.clippedControls.map((c) => c.testId),
          overlapping: report.overlappingControls,
          occluded: report.occludedControls.map((c) => `${c.testId} under ${c.coveredBy?.testId ?? '?'}`),
          overflow: report.horizontalOverflows.map((c) => c.testId),
        };
      },
      { message: `${where}: layout audit` },
    )
    .toEqual({ clipped: [], overlapping: [], occluded: [], overflow: [] });
}

/**
 * The guide adds no callout: its layer holds only the rings, the strip and the shade, no
 * note or callout shows anywhere, and no row mark, pip or step-list mark carries a digit.
 */
async function expectQuietGuide(page: Page, where: string) {
  const found = await page.evaluate((surfaces) => {
    const host = document.querySelector('[data-testid="tutorial-layer-host"]');
    const strays = Array.from(host?.children ?? [])
      .filter((el) => !el.matches('[data-testid="tutorial-shade"], [data-testid^="tutorial-ring"], [data-testid="tutorial-strip"]'))
      .map((el) => el.outerHTML.slice(0, 80));
    const guide = Array.from(document.querySelectorAll(surfaces));
    const notes = guide.flatMap((el) =>
      Array.from(el.querySelectorAll('[role="note"], [role="tooltip"], [role="dialog"]')).map((n) => n.outerHTML.slice(0, 80)),
    );
    const callouts = Array.from(document.querySelectorAll('[class*="callout" i], [data-testid*="callout"]')).map((el) =>
      el.outerHTML.slice(0, 80),
    );
    const marks = Array.from(
      document.querySelectorAll(
        '[data-testid="tutorial-pips"], [data-testid="tutorial-step-list"] [role="option"] > [data-state]',
      ),
    )
      .map((el) => el.textContent ?? '')
      .filter((text) => /\d/.test(text));
    return { strays, notes, callouts, marks };
  }, TUTORIAL_GUIDE_SURFACES);
  expect(found, `${where}: guide adds no callout and no numbered mark`).toEqual({
    strays: [],
    notes: [],
    callouts: [],
    marks: [],
  });
}

/**
 * The ring takes its target's shape: each ring corner is square where the target's is square and
 * at least as round as the target's where it is rounded, so the outline never cuts a corner.
 */
async function expectRingShaped(page: Page, testId: string) {
  await expect
    .poll(() =>
      page.evaluate((id) => {
        const ring = document.querySelector<HTMLElement>('[data-testid="tutorial-ring"]');
        const target = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
        if (!ring || !target) return 'missing';
        const sides = ['TopLeft', 'TopRight', 'BottomRight', 'BottomLeft'] as const;
        const px = (el: HTMLElement, side: (typeof sides)[number]) =>
          Number.parseFloat(getComputedStyle(el)[`border${side}Radius`]);
        return sides
          .filter((side) => {
            const t = px(target, side);
            const r = px(ring, side);
            return t > 0 ? r < t : r !== 0;
          })
          .join(',');
      }, testId),
    )
    .toBe('');
}

/** The current step's task marks in the guide, in order, by `data-state`. */
async function expectRows(page: Page, states: string[]) {
  await expect
    .poll(() =>
      page
        .locator('[data-testid="tutorial-dock"] [data-testid="tutorial-pips"] [data-state]')
        .evaluateAll((els) => els.map((el) => el.getAttribute('data-state'))),
    )
    .toEqual(states);
}

async function expectPinnedTask(page: Page, label: string) {
  const pin = page.getByTestId('tutorial-pin');
  await expect(pin.getByTestId('tutorial-pips')).toHaveCount(1);
  await expect(pin.getByTestId('tutorial-step-button')).toHaveText(`Step 6 of ${TUTORIAL_STEP_COUNT}`);
  await expect(pin.getByTestId('tutorial-locate')).toContainText(label);
}

/** The `data-testid` of the first short trailing page's "lines on p." link in the inspector. */
async function firstShortPageLink(page: Page): Promise<string> {
  const link = page.locator('[data-testid^="trailing-page-"]').first();
  await expect(link).toBeVisible();
  return (await link.getAttribute('data-testid'))!;
}

/** Opens the step list and jumps to the 1-based `step`; its starter puts the studio in place. */
async function jumpToStep(page: Page, step: number) {
  await page.getByTestId('tutorial-step-button').click();
  await page.getByTestId('tutorial-step-list').getByRole('option').nth(step - 1).click();
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', String(step));
}

/**
 * How the ring sits on the shown control `testId`: the gap from each of the control's edges out
 * to the ring's outer edge (0 means the line sits just inside that edge), and whatever else lies
 * under the ring's line where it runs outside the control.
 */
async function ringFit(page: Page, testId: string) {
  return page.evaluate((id) => {
    const ring = document.querySelector('[data-testid="tutorial-ring"]')?.getBoundingClientRect();
    const target = Array.from(document.querySelectorAll(`[data-testid="${id}"]`)).find((el) => {
      const b = el.getBoundingClientRect();
      return b.width > 0 && b.height > 0;
    });
    if (!ring || !target) return null;
    const t = target.getBoundingClientRect();
    const gaps = {
      top: Math.round(t.top - ring.top),
      right: Math.round(ring.right - t.right),
      bottom: Math.round(ring.bottom - t.bottom),
      left: Math.round(t.left - ring.left),
    };
    const crossed: string[] = [];
    const probe = (side: string, x: number, y: number) => {
      const hit = document.elementFromPoint(x, y);
      if (!hit || (hit !== target && !hit.contains(target) && !target.contains(hit))) {
        crossed.push(`${side}: ${hit?.getAttribute('data-testid') ?? hit?.tagName ?? 'nothing'}`);
      }
    };
    for (const f of [0.15, 0.5, 0.85]) {
      if (gaps.top > 0) probe('top', t.left + t.width * f, (ring.top + t.top) / 2);
      if (gaps.bottom > 0) probe('bottom', t.left + t.width * f, (ring.bottom + t.bottom) / 2);
      if (gaps.left > 0) probe('left', (ring.left + t.left) / 2, t.top + t.height * f);
      if (gaps.right > 0) probe('right', (ring.right + t.right) / 2, t.top + t.height * f);
    }
    return { gaps, crossed };
  }, testId);
}

/** `RING_REPEAT_MS`: how long the ring waits, with no input, before it pings again. */
const RING_REPEAT_MS = 3000;
/** `DIM_MS`: how long a dim holds the page, on "Show me where" and as each step begins. */
const DIM_MS = 4000;
/** The ring checks for a repeat every 250 ms; the paused page clock runs in steps that long. */
const CLOCK_STEP_MS = 250;

/** Stops the page clock that `page.clock.install()` set going, so only `pingsOver` moves it. */
async function pauseClock(page: Page) {
  // Leave the browser a full minute to receive the command under load. pauseAt jumps instantly,
  // and pingsOver samples the starting cycle after the jump.
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
}

/**
 * Runs the paused page clock for `ms` in `CLOCK_STEP_MS` steps, and returns the page time, from
 * the start, of each step in which the ring pinged (its `data-ping-cycle` changed).
 */
async function pingsOver(page: Page, ms: number): Promise<number[]> {
  const cycle = () =>
    page.evaluate(() => document.querySelector('[data-testid="tutorial-ring"]')?.getAttribute('data-ping-cycle'));
  const pings: number[] = [];
  let last = await cycle();
  for (let at = CLOCK_STEP_MS; at <= ms; at += CLOCK_STEP_MS) {
    await page.clock.runFor(CLOCK_STEP_MS);
    const now = await cycle();
    if (now !== last) pings.push(at);
    last = now;
  }
  return pings;
}

/** `testId`'s centre is not covered: the topmost element there sits inside `within`. */
async function expectUncovered(page: Page, testId: string, within: string) {
  const hit = await page.evaluate(
    ({ testId, within }) => {
      const el = document.querySelector(`[data-testid="${testId}"]`);
      if (!el) return 'missing';
      const r = el.getBoundingClientRect();
      const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return top?.closest(`[data-testid="${within}"]`) ? 'inside' : (top?.outerHTML.slice(0, 80) ?? 'nothing');
    },
    { testId, within },
  );
  expect(hit, `${testId} reachable`).toBe('inside');
}

async function pickOption(page: Page, selectTestId: string, option: string) {
  await page.getByTestId(selectTestId).click();
  await page.getByRole('option', { name: option, exact: true }).click();
  await expect(page.getByTestId(selectTestId)).toContainText(option);
}

/** Imposed PDF page objects, counted from the page tree's leaf dictionaries. */
function pdfPageCount(pdf: Buffer): number {
  return (pdf.toString('latin1').match(/\/Type\s*\/Page(?![a-zA-Z])/g) ?? []).length;
}

/** How much of each page slot shows inside the stage's scroll viewport, and how centred it is. */
async function stageFraming(page: Page, stageId: string, pageIds: string[]) {
  return page.evaluate(
    ({ stageId, pageIds }) => {
      const stage = document.querySelector<HTMLElement>(`[data-testid="${stageId}"]`)!;
      const s = stage.getBoundingClientRect();
      const viewLeft = s.left + stage.clientLeft;
      const viewRight = viewLeft + stage.clientWidth;
      const spacers = stage.querySelectorAll('[data-testid="spread-book"] > [aria-hidden="true"]');
      return {
        // The spine is a hairline; a blank page spacer is page-wide.
        blankSpacers: [...spacers].filter((el) => el.getBoundingClientRect().width > 20).length,
        pages: pageIds.map((id) => {
          const r = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
          const shownW = Math.max(0, Math.min(r.right, viewRight) - Math.max(r.left, viewLeft));
          return {
            shownRatio: shownW / Math.min(r.width, stage.clientWidth),
            centreOffset: Math.abs((r.left + r.right) / 2 - (viewLeft + viewRight) / 2),
            width: r.width,
          };
        }),
        viewWidth: stage.clientWidth,
      };
    },
    { stageId, pageIds },
  );
}

/** Zooms in step by step; a solo page stays centred and in view, never pushed off by a blank slot. */
async function expectSoloPageFramedWhileZooming(page: Page, stageId: string, pageId: string) {
  let lastWidth = 0;
  for (let click = 1; click <= 4; click++) {
    await page.getByTestId('btn-zoom-in').click();
    await expect
      .poll(async () => (await stageFraming(page, stageId, [pageId])).pages[0].width)
      .toBeGreaterThan(lastWidth + 1);
    const framing = await stageFraming(page, stageId, [pageId]);
    const [solo] = framing.pages;
    lastWidth = solo.width;
    expect(solo.shownRatio, `${pageId} after ${click} zoom-in clicks`).toBeGreaterThanOrEqual(0.8);
    // While the two-page spread still fits, the page keeps its recto or verso side.
    if (solo.width * 2 + 48 > framing.viewWidth + 8) {
      expect(solo.centreOffset, `${pageId} centred after ${click} clicks`).toBeLessThanOrEqual(4);
      expect(framing.blankSpacers).toBe(0);
    } else {
      expect(solo.shownRatio).toBeGreaterThanOrEqual(0.99);
    }
  }
  expect(lastWidth * 2 + 48, 'zooming reached an overflowing spread').toBeGreaterThan(
    (await stageFraming(page, stageId, [pageId])).viewWidth,
  );
}

test.describe('Tutorial on the real engine, fitted spreads, command palette & UX polish', () => {
  test('the main landmark follows the book and engine progress uses its visible label', async ({ page }, testInfo) => {
    if (testInfo.project.name === 'browser-wasm') {
      let release!: () => void;
      const held = new Promise<void>((resolve) => { release = resolve; });
      await page.route(/\/quire_wasm_bg[^/]*\.wasm$/, async (route) => {
        await held;
        await route.continue();
      }, { times: 1 });
      try {
        await page.goto('/studio');
        const progress = page.getByTestId('boot-progress');
        await expect(progress).toBeVisible();
        const label = await progress.innerText();
        expect(label).toBeTruthy();
        await expect(progress.getByRole('progressbar')).toHaveAccessibleName(label);
      } finally {
        release();
      }
    } else {
      await page.goto('/studio');
    }

    const main = page.getByRole('main');
    await expect(main.getByTestId('welcome-import-file')).toBeVisible();
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'workshop.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(main.getByTestId('preview-svg-page-1')).toBeVisible();
    await expect(main).toHaveCount(1);
    const status = page.getByTestId('status-bar');
    await expect(status).toHaveRole('status');
    await expect(status).toHaveAttribute('aria-live', 'polite');
    await page.getByTestId('btn-close-book-home').click();
    await expect(main.getByTestId('welcome-import-file')).toBeVisible();
    await expect(main).toHaveCount(1);
  });

  test('opening cards own the keyboard until the first action and never skip on held Enter', async ({ page }) => {
    await bootStudio(page);
    await page.getByTestId('welcome-tutorial-book').click();
    const opening = page.getByTestId('tutorial-orientation');
    for (const stage of ['intro', 'map']) {
      await expect(opening).toHaveAttribute('data-stage', stage, { timeout: 40_000 });
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
      for (const key of ['ArrowRight', 'PageDown', 'Control+k', 'Control+f']) await page.keyboard.press(key);
      await expect(page.getByTestId('command-palette')).toHaveCount(0);
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
      await acknowledgeWithHeldEnter(page);
    }
    await expectRingOn(page, 'btn-next-spread');
    await page.keyboard.press('ArrowRight');
    await expectRingOn(page, 'tutorial-next');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
  });

  test('the tutorial walks the sample book to a print-ready PDF: the ring hops control to control, rows tick in order, each result waits for Next, and Escape never ends it', async ({
    page,
  }, testInfo) => {
    test.setTimeout(240_000);
    await openTutorialBook(page, { width: 1366, height: 768 });
    const studio = page.locator('[data-quire-studio]');
    const dock = page.getByTestId('tutorial-dock');
    const step = (n: number) => expect(studio).toHaveAttribute('data-quire-tutorial-step', String(n));

    // spreads: Turn the pages. The rail stands right of the workspace.
    await expect(dock).toBeVisible();
    await expect(page.getByTestId('tutorial-step-button')).toHaveText(`Step 1 of ${TUTORIAL_STEP_COUNT}`);
    await expect(page.getByTestId('tutorial-title')).toHaveText('Turn the pages');
    await expectRows(page, ['current']);
    await expectRingOn(page, 'btn-next-spread');
    await expectRingShaped(page, 'btn-next-spread');
    await expectQuietGuide(page, 'step 1');
    await expectLayoutClean(page, 'step 1 rail at 1366');

    // The open step list names steps by title only, and Escape closes it back to its button.
    await page.getByTestId('tutorial-step-button').click();
    await expect(page.getByTestId('tutorial-step-list').getByRole('option')).toHaveCount(TUTORIAL_STEP_COUNT);
    await expectQuietGuide(page, 'step list open');
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('tutorial-step-list')).toHaveCount(0);
    await expect(page.getByTestId('tutorial-step-button')).toBeFocused();

    // Escape with nothing open folds the rail to the strip; the tutorial stays on its step.
    await page.keyboard.press('Escape');
    const strip = page.getByTestId('tutorial-strip');
    await expect(strip).toBeVisible();
    await expect(dock).toHaveCount(0);
    await step(1);
    await strip.getByTestId('tutorial-expand').click();
    await expect(dock).toBeVisible();
    // Folding with the dock's own button hands focus to the strip's Expand button.
    await dock.getByTestId('tutorial-expand').click();
    await expect(strip.getByTestId('tutorial-expand')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(dock.getByTestId('tutorial-title')).toBeFocused();

    // Asking where first by pointer and then by keyboard must not perform the page turn.
    const locate = page.getByTestId('tutorial-locate');
    await locate.click();
    await expect(page.getByTestId('tutorial-shade')).toHaveAttribute('data-mode', 'locate');
    await locate.press('Enter');
    await expectRingOn(page, 'btn-next-spread');
    await expectRows(page, ['current']);
    await page.getByTestId('btn-next-spread').click();
    await expectTutorialStepDone(page, 1);

    // edit: Fix a paragraph. The starter opens Chapter I; Text view opens on its marked paragraph.
    await step(2);
    await expectRows(page, ['current']);
    await expectRingOn(page, 'view-mode-edit');
    await expect(dock.locator('blockquote mark')).toHaveText(MARKER_TEXT);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    await page.getByTestId('view-mode-edit').click();
    const firstCard = page.locator('[data-testid^="block-card-"]').first();
    const cardId = (await firstCard.getAttribute('data-testid'))!;
    expect(cardId).toMatch(/^block-card-\d+-0$/);
    const textarea = firstCard.locator('textarea');
    const original = await textarea.inputValue();
    const selection = () => textarea.evaluate((el: HTMLTextAreaElement) =>
      el.value.slice(el.selectionStart, el.selectionEnd));
    await expect.poll(selection).toBe(`${MARKER_TEXT} `);
    await locate.click();
    await expectRingOn(page, cardId.replace('block-card-', 'block-editor-'));
    await expect.poll(selection).toBe(`${MARKER_TEXT} `);
    await textarea.fill(original.slice(55));
    await expectRingOn(page, 'tutorial-restore-paragraph');
    await page.getByTestId('tutorial-restore-paragraph').click();
    await expect(textarea).toHaveValue(original);
    await expect.poll(selection).toBe(`${MARKER_TEXT} `);
    await textarea.press('Backspace');
    const saveId = cardId.replace('block-card-', 'save-block-');
    await expectRingOn(page, saveId);
    await expect(page.getByTestId(saveId)).toHaveText('Apply');
    await page.getByTestId(saveId).click();
    await expectRows(page, ['done']);
    await expect(firstCard).not.toContainText(MARKER_TEXT);
    await expectRingOn(page, 'tutorial-next');
    await expect(page.getByTestId('tutorial-result').locator('del')).toHaveText(MARKER_TEXT);
    await acknowledgeWithHeldEnter(page);

    // quotes: Fix the quotes. Text view brings the Manuscript tab forward, so the ring goes straight to its command.
    await step(3);
    await expectRows(page, ['current', 'upcoming']);
    await expect(page.getByTestId('ribbon-tab-manuscript')).toHaveAttribute('aria-selected', 'true');
    await expectRingOn(page, 'ribbon-smart-typography');
    await expect(dock.locator('blockquote mark')).toHaveText(['"', '"']);
    await page.getByTestId('ribbon-smart-typography').click();
    // The guide stays beside the proofing dialog.
    await expect(page.getByTestId('btn-smart-apply')).toBeVisible();
    await expect(dock).toBeVisible();
    await expect(page.getByTestId('tutorial-strip')).toHaveCount(0);
    await expectRingOn(page, 'btn-smart-apply');
    // The shared header stays aligned. The guide controls follow their own text.
    await expect(locate).toContainText('Compare Now and After');
    for (const ids of [
      ['tutorial-prev', 'tutorial-next'],
    ]) {
      const boxes = await Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));
      const centres = boxes.map((box) => box!.y + box!.height / 2);
      expect(Math.max(...centres) - Math.min(...centres), ids.join(', ')).toBeLessThanOrEqual(0.5);
      expect(new Set(boxes.map((box) => box!.height)).size).toBe(1);
    }
    // The review opens on Now, with the quotes to change marked; After is one press away.
    const resultView = (name: 'Now' | 'After') =>
      page.getByTestId('text-result-view').getByRole('radio', { name, exact: true });
    await expect(resultView('Now')).toBeChecked();
    await resultView('After').click();
    await expect(resultView('After')).toBeChecked();
    await expectRingOn(page, 'btn-smart-apply');
    await page.getByTestId('btn-smart-apply').click();
    await expectRingOn(page, 'view-mode-spread');
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('tutorial-result').locator('blockquote mark')).toHaveText(['“', '”']);
    await expectTutorialStepDone(page, 3);

    // Back reads the saved passage and changes nothing. There is no second Smart Typography pass to apply.
    await page.getByTestId('tutorial-prev').click();
    await step(3);
    await expect(page.getByTestId('tutorial-result')).toBeVisible();
    await expect(page.getByTestId('tutorial-result').locator('blockquote mark')).toHaveCount(0);
    await expect(page.getByTestId('btn-redo')).toBeDisabled();
    // Repeat step undoes the quotes with one notice and starts the step again; Redo brings them back.
    const redoStep = page.getByTestId('tutorial-redo-step');
    await expect(redoStep).toBeVisible();
    await redoStep.click();
    await expect(page.getByTestId('toast-stack')).toContainText('Undid 1 change. Redo brings it back.');
    await expectRows(page, ['current', 'upcoming']);
    await expect(dock.locator('blockquote mark')).toHaveText(['"', '"']);
    await expect(redoStep).toHaveCount(0);
    await page.getByTestId('btn-redo').click();
    await expectTutorialStepDone(page, 3);

    // typeset: Style and compile.
    await step(4);
    await expectRows(page, ['current', 'upcoming', 'upcoming']);
    // Spread view brought the Design tab forward, so the ring goes straight to its command.
    await expect(page.getByTestId('ribbon-tab-design')).toHaveAttribute('aria-selected', 'true');
    await expectRingOn(page, 'btn-more-typeset-options');
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    await expectRows(page, ['done', 'current', 'upcoming']);
    await expectRingOn(page, 'options-section-heads');
    await page.getByTestId('options-section-heads').click();
    await expectRingOn(page, 'select-page-number-position');
    await expectRingShaped(page, 'select-page-number-position');
    // The dialog opens beside the rail, which stays lit above the backdrop and reachable.
    await expect(dock).toHaveAttribute('data-lit', '');
    const [railBox, dialogBox] = [(await dock.boundingBox())!, (await bookOptions.boundingBox())!];
    expect(dialogBox.x + dialogBox.width).toBeLessThanOrEqual(railBox.x + 1);
    await expectUncovered(page, 'tutorial-next', 'tutorial-dock');
    await expectUncovered(page, 'tutorial-step-button', 'tutorial-dock');
    await expectQuietGuide(page, 'step 4 Book Options');
    await expectLayoutClean(page, 'step 4 Book Options at 1366');

    // Escape inside Book Options closes the dialog only; the opened row stays ticked.
    await page.keyboard.press('Escape');
    await expect(bookOptions).toHaveCount(0);
    await step(4);
    await expect(dock).toBeVisible();
    await expectRows(page, ['done', 'current', 'upcoming']);
    await expectRingOn(page, 'btn-more-typeset-options');
    await expect(locate).toContainText('Open Book Options.');
    await page.getByTestId('btn-more-typeset-options').click();
    await expectRingOn(page, 'options-section-heads');
    await page.getByTestId('options-section-heads').click();
    await expectRingOn(page, 'select-page-number-position');

    await pickOption(page, 'select-page-number-position', 'Bottom outer');
    await expectRows(page, ['done', 'done', 'current']);
    await expectRingOn(page, 'book-options-close');
    await expect(page.getByTestId('tutorial-locate')).toContainText('Click “Close”.');
    await page.getByTestId('book-options-close').click();
    await expect(bookOptions).toHaveCount(0);
    await expectRingOn(page, 'ribbon-compile-book');
    const guideRing = page.getByTestId('tutorial-ring');
    await expect(guideRing).toHaveCSS('box-shadow', /inset/);
    await page.getByTestId('ribbon-compile-book').click();
    // Before Next: the canvas turns to the first numbered page and marks its folio there. The
    // note beside the mark leaves every control reachable.
    const folioMark = page.locator('[data-canvas-page] [data-change-cue="folio"]');
    await expect(folioMark).toBeVisible();
    await expect(folioMark.locator('[data-change-note]')).toContainText('Page number, now here.');
    await expectLayoutClean(page, 'step 4 folio mark');
    await expectTutorialStepDone(page, 4);
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready');
    // Bottom outer moves the folio without changing the page count.
    await expect(studio).toHaveAttribute('data-quire-pages', SAMPLE.totalPages);

    // inspect: the sample opens with protection off. Review both isolated lines, then turn it on.
    await step(5);
    await expect(studio).toHaveAttribute('data-quire-short-trailing', SAMPLE.shortTrailing);
    await exerciseWidows(page, [26, 27]);

    // endings keeps the inspector open for the separate chapter endings lesson.
    await step(6);
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();
    // At 1280px and up the guide shares the inspector's column as a compact card above its header.
    const pin = inspector.getByTestId('tutorial-pin');
    await expect(pin).toBeVisible();
    await expect(dock).toHaveCount(0);
    const pinBox = (await pin.boundingBox())!;
    const headerClose = (await page.getByTestId('craft-inspector-close').boundingBox())!;
    expect(pinBox.y + pinBox.height).toBeLessThanOrEqual(headerClose.y + 1);
    await expectInside(pin, inspector);
    const trailingHead = page.getByTestId('inspector-tab-trailing');
    await expect(trailingHead).toHaveAttribute('aria-expanded', 'false');
    await expectPinnedTask(page, 'Open Short Trailing Pages.');
    await expectRingOn(page, 'inspector-tab-trailing');
    await expectQuietGuide(page, 'step 6 pinned card');
    await expectLayoutClean(page, 'step 6 pinned card at 1366');

    // Escape with the inspector open closes the inspector only.
    await page.keyboard.press('Escape');
    await expect(inspector).toHaveCount(0);
    await step(6);
    await expect(dock).toBeVisible();
    await expectRingOn(page, 'status-inspector-toggle');
    await page.getByTestId('status-inspector-toggle').click();
    await expect(trailingHead).toHaveAttribute('aria-expanded', 'false');
    await expectRingOn(page, 'inspector-tab-trailing');
    await trailingHead.click();
    // See the short page first: the ring frames its "lines on p." link, not the whole row.
    const shortPage = await firstShortPageLink(page);
    await expectRingOn(page, shortPage);
    await expectPinnedTask(page, `Click “${await page.getByTestId(shortPage).innerText()}”.`);
    await page.getByTestId(shortPage).click();
    // Then see what each chapter would change, before the book changes.
    await expectPinnedTask(page, 'Check');
    await expectRingOn(page, 'inspector-nudge-preview');
    await page.getByTestId('inspector-nudge-preview').click();
    await expectPinnedTask(page, `Click “Tighten ${SAMPLE.shortTrailing} chapters”.`);
    await expectRingOn(page, 'inspector-nudge-apply-previewed');
    await expect(page.getByTestId('inspector-nudge-apply-previewed')).toHaveText(
      `Tighten ${SAMPLE.shortTrailing} chapters`,
    );
    await applyPreviewedEndings(page);
    await inspectOtherChapter(page);
    await expectTutorialStepDone(page, 6);
    await expect(studio).toHaveAttribute('data-quire-short-trailing', '0');
    await expect(studio).toHaveAttribute('data-quire-pages', SAMPLE.totalPages);
    await expect(studio).toHaveAttribute('data-quire-sheets', SAMPLE.totalSheets);

    // impose closes the inspector and brings back the full rail to prepare sheets for folding.
    await step(7);
    await expect(inspector).toHaveCount(0);
    await expect(dock).toBeVisible();
    await expect(page.getByTestId('tutorial-pin')).toHaveCount(0);
    await expectRows(page, ['current', 'upcoming', 'upcoming']);
    await expectRingOn(page, 'ribbon-tab-print');
    await openTab(page, 'print');
    await expectRingOn(page, 'ribbon-impose-options');
    await page.getByTestId('ribbon-impose-options').click();
    const imposeOptions = page.getByTestId('impose-options-dialog');
    await expect(imposeOptions).toBeVisible();
    await expectRows(page, ['done', 'current', 'upcoming']);
    await expectRingOn(page, 'select-sewing-mode');
    await expect(dock).toHaveAttribute('data-lit', '');
    await expectQuietGuide(page, 'step 7 Impose Options');
    await expectLayoutClean(page, 'step 7 Impose Options at 1366');
    await pickOption(page, 'select-sewing-mode', 'Signature centerfold');
    await expectRows(page, ['done', 'done', 'current']);
    await expectRingOn(page, 'impose-options-close');
    await expect(page.getByTestId('tutorial-locate')).toContainText('Click “Close”.');
    await page.getByTestId('impose-options-close').click();
    await expect(imposeOptions).toHaveCount(0);
    await expectRingOn(page, 'ribbon-impose-view');
    // The empty canvas offers the same command, so it is ringed too.
    await expect.poll(async () => {
      const [ring, twin] = await Promise.all([
        page.getByTestId('tutorial-ring-equal').boundingBox(),
        page.getByTestId('btn-impose-from-canvas').boundingBox(),
      ]);
      return !!ring && !!twin && Math.abs(ring.x - twin.x) <= 6 && Math.abs(ring.y - twin.y) <= 6 &&
        Math.abs(ring.width - twin.width) <= 12 && Math.abs(ring.height - twin.height) <= 12;
    }, { message: 'equal ring on the canvas command' }).toBe(true);
    await page.getByTestId('ribbon-impose-view').click();
    const sheetBar = page.getByTestId('imposed-toolbar');
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-index', SAMPLE.centerfoldSheet);
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-side', 'back');
    // The horn is switched off: the last lesson and the finish fetch no sound.
    const hornRequests: string[] = [];
    page.on('request', (req) => {
      if (/party-horn.*\.mp3/i.test(req.url())) hornRequests.push(req.url());
    });
    const markedFace = page.getByTestId('imposed-side-8');
    await expect(markedFace.locator('canvas')).toBeVisible({ timeout: 30_000 });
    await expect(markedFace.getByTestId('sheet-fold-guides')).toHaveCount(0);
    await expectTutorialStepDone(page, 7);
    await expect(markedFace.getByTestId('sheet-fold-guides')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'imposed');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();

    // export keeps the centre fold in view and uses Search to download these sheets.
    await step(8);
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-index', SAMPLE.centerfoldSheet);
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-side', 'back');
    // Back shows the finished sheets lesson as it ended, though its first row opens a dialog.
    await page.getByTestId('tutorial-prev').click();
    await step(7);
    await expect(page.getByTestId('tutorial-result')).toBeVisible();
    await expect(page.getByTestId('tutorial-redo-step')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'imposed');
    await page.getByTestId('tutorial-next').click();
    await step(8);
    await expectRows(page, ['current', 'upcoming', 'upcoming']);
    await expectRingOn(page, 'btn-command-palette');
    await page.getByTestId('btn-command-palette').click();
    const palette = page.getByTestId('command-palette');
    await expect(palette).toBeVisible();
    await expectRows(page, ['done', 'current', 'upcoming']);
    await expectRingOn(page, 'command-palette-input');
    await page.getByTestId('command-palette-input').fill('PDF');
    await expectRingOn(page, 'palette-item-download-sheets');
    await expectQuietGuide(page, 'step 8 search');
    await page.getByTestId('palette-item-download-sheets').click();
    await expect(palette).toHaveCount(0);
    const preflight = page.getByTestId('export-preflight-dialog');
    await expect(preflight).toBeVisible();
    // The sample's borderline illustrations are the only open notes, counted in one row.
    await expect(preflight.getByTestId('preflight-findings').locator('li')).toHaveText([
      new RegExp(`^${SAMPLE.imageWarnings}images? that may print blurry$`),
    ]);
    await expect(studio).toHaveAttribute('data-quire-image-warnings', String(SAMPLE.imageWarnings));
    await expectRows(page, ['done', 'done', 'current']);
    await expectRingOn(page, 'preflight-download-anyway');
    await expectQuietGuide(page, 'step 8 preflight');
    await expectLayoutClean(page, 'step 8 preflight at 1366');
    const download = page.waitForEvent('download');
    await page.getByTestId('preflight-download-anyway').click();
    const pdf = await readDownloadBuffer(await download);
    expectValidPdfBuffer(pdf, 100_000);
    expect(pdfPageCount(pdf), 'imposed PDF pages').toBe(SAMPLE.imposedPdfPages);
    await expect(preflight).toHaveCount(0);
    await expect(dock.getByTestId('tutorial-result')).toContainText('PDF');
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(0);

    // Acknowledging the result opens the finish card with one burst and no dialog in the way.
    await expectTutorialStepDone(page, 8);
    await step(TUTORIAL_STEP_COUNT + 1);
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(1);
    await expect(page.locator('[role="dialog"]:visible, [role="alertdialog"]:visible')).toHaveCount(0);
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
    const finish = page.getByTestId('tutorial-finish');
    await expect(finish).toBeVisible();
    await expect(page.getByTestId('tutorial-title')).toHaveText('Sample complete');
    await expect(finish).toContainText('Your practice PDF is ready.');
    expect(hornRequests).toEqual([]);
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(0, { timeout: 10_000 });
    // A button's hover transition may still run; a keyframe animation would be the card's own.
    const motion = await page.evaluate(() => ({
      animations: document
        .querySelector('[data-testid="tutorial-dock"]')!
        .getAnimations({ subtree: true })
        .filter((a) => !(a instanceof CSSTransition)).length,
      fixedCanvases: Array.from(document.querySelectorAll('canvas')).filter(
        (c) => getComputedStyle(c).position === 'fixed',
      ).length,
    }));
    expect(motion).toEqual({ animations: 0, fixedCanvases: 0 });
    await expectQuietGuide(page, 'finish');
    await expectLayoutClean(page, 'finish card at 1366');
    // Reaching the card finishes the tutorial; a reload or a close here never offers the last step again.
    const reached = await page.evaluate(() => JSON.parse(window.localStorage.getItem('quire.tutorial') ?? 'null'));
    expect(reached).toMatchObject({ v: 3, status: 'done', step: TUTORIAL_STEP_COUNT, total: TUTORIAL_STEP_COUNT });

    if (testInfo.project.name === 'local-native') {
      await page.getByTestId('tutorial-finish-shelf').click();
      await expect(page.getByTestId('confirm-close-book')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('replace-book-confirm')).toHaveCount(0);
      await expect(finish).toBeVisible();
    }

    // Keep exploring leaves the finished sample open.
    await page.getByTestId('tutorial-finish-explore').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await expect(page.locator(TUTORIAL_GUIDE_SURFACES)).toHaveCount(0);
    await expect(page.getByTestId('btn-tutorial')).toHaveCount(0);
    const progress = await page.evaluate(() => JSON.parse(window.localStorage.getItem('quire.tutorial') ?? 'null'));
    expect(progress).toMatchObject({ v: 3, status: 'done', step: TUTORIAL_STEP_COUNT, total: TUTORIAL_STEP_COUNT });

    await openTab(page, 'file');
    await page.getByTestId('ribbon-close-book').click();
    const shell = page.getByTestId('welcome-dropzone');
    if (testInfo.project.name === 'local-native') {
      const confirmClose = page.getByTestId('confirm-close-book');
      await expect(shell.or(confirmClose)).toBeVisible();
      if (await confirmClose.isVisible()) await confirmClose.click();
    }
    if (testInfo.project.name === 'local-native') {
      await expect(shell).toHaveAttribute('data-landing-state', 'first-visit');
      await expect(page.getByTestId('welcome-tutorial-book')).toBeVisible();
    } else {
      await expect(shell).toHaveAttribute('data-landing-state', 'shelf');
      await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(0);
      await expect(page.getByTestId('welcome-tutorial-replay')).toBeVisible();
    }
  });

  test('reversing a required choice restores its guide and withdraws the result', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, 7);
    await expectRingOn(page, 'ribbon-tab-print');
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-options').click();
    const mode = 'select-sewing-mode';
    await expectRingOn(page, mode);
    await pickOption(page, mode, 'Signature centerfold');
    await expectRingOn(page, 'impose-options-close');
    await pickOption(page, mode, 'Off');
    await expectRows(page, ['done', 'current', 'upcoming']);
    await expectRingOn(page, mode);
    await pickOption(page, mode, 'Signature centerfold');
    await page.keyboard.press('Escape');
    await expectRingOn(page, 'ribbon-impose-view');

    // Hold the completion delay while the actual render and Undo run in the engine.
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await page.getByTestId('ribbon-impose-view').press('Enter');
    await expectRows(page, ['done', 'done', 'done']);
    await whilePending(page, 'undo', () => page.getByTestId('btn-undo').press('Enter'), async () => {
      await page.clock.runFor(2_000);
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '7');
    });
    await expectRows(page, ['done', 'current', 'upcoming']);
    await page.clock.runFor(2_000);
    await page.clock.resume();
    await expectRingOn(page, 'ribbon-impose-options');

    // Explicit navigation stays available even with an unfinished goal.
    await page.getByTestId('tutorial-next').press('Enter');
    await expect(page.getByTestId('tutorial-title')).toHaveText('Download the PDF');
  });

  test('the close button ends the tutorial at any step and the top-bar button reopens it there', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    const studio = page.locator('[data-quire-studio]');
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    // A click can remove its own button. The next Tab must still start in the guide.
    await page.getByTestId('tutorial-expand').click();
    await page.getByTestId('tutorial-strip').getByTestId('tutorial-expand').click();
    await expect(page.getByTestId('tutorial-title')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('tutorial-locate')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('tutorial-prev')).toBeFocused();
    await closeTutorialGuide(page);
    const resume = page.getByTestId('btn-tutorial');
    await expect(resume).toBeFocused();
    expect(await resume.evaluate((button) => button.matches(':focus-visible'))).toBe(false);
    const progress = await page.evaluate(() => JSON.parse(window.localStorage.getItem('quire.tutorial') ?? 'null'));
    expect(progress).toMatchObject({ v: 3, status: 'active', step: 2, total: TUTORIAL_STEP_COUNT });

    await page.getByTestId('btn-tutorial').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    await expect(page.getByTestId('tutorial-dock')).toBeVisible();
    await expect(page.getByTestId('tutorial-title')).toHaveText('Fix a paragraph');
  });

  test('keyboard focus follows the guide through close, resume and finish', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    const title = page.getByTestId('tutorial-title');
    await page.getByTestId('tutorial-next').press('Enter');
    await expect(title).toHaveText('Fix a paragraph');
    await expect(title).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(page.getByTestId('tutorial-close')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('btn-tutorial')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(title).toHaveText('Fix a paragraph');
    await expect(title).toBeFocused();

    await jumpToStep(page, TUTORIAL_STEP_COUNT);
    await page.getByTestId('tutorial-next').press('Enter');
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    await expect(title).toBeFocused();
    // Keep exploring is the primary exit, so it comes first.
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('tutorial-finish-explore')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.locator('[data-testid^="ribbon-tab-"][aria-selected="true"]')).toBeFocused();
  });

  test('Check keeps page links in place and the guide asks for a fresh preview after a limit changes', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 1366, height: 850 });
    await jumpToStep(page, 5);
    await exerciseWidows(page);
    await page.getByTestId('inspector-tab-trailing').click();
    const links = page.locator('[data-testid^="trailing-page-"]');
    const positions = () => links.evaluateAll((els) => els.map((el) => {
      const { x, y } = el.getBoundingClientRect();
      return [Math.round(x), Math.round(y)];
    }));
    await expectRingOn(page, await firstShortPageLink(page));
    const initial = await positions();
    await links.first().click();
    await expectRingOn(page, 'inspector-nudge-preview');
    await expect.poll(positions).toEqual(initial);
    await page.getByTestId('inspector-nudge-preview').click();
    await expectRingOn(page, 'inspector-nudge-apply-previewed');
    await expect.poll(positions).toEqual(initial);

    const limit = page.getByTestId('inspector-max-leading');
    const original = await limit.inputValue();
    await limit.fill('0.55');
    await limit.blur();
    await expect(page.getByTestId('inspector-nudge-apply-previewed')).toHaveCount(0);
    await expectRingOn(page, 'inspector-nudge-preview');
    await expectPinnedTask(page, 'Check');
    await expect(page.getByTestId('tutorial-pin')).toContainText('Check');
    await expect.poll(positions).toEqual(initial);
    await limit.fill(original);
    await limit.blur();
    await expectRingOn(page, 'inspector-nudge-apply-previewed');
    await expectPinnedTask(page, `Click “Tighten ${SAMPLE.shortTrailing} chapters”.`);
  });

  test('Tune keeps the editor and Next reachable and follows the chapter from empty Sheets', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await turnOnWidowGuard(page);
    await jumpToStep(page, 6);
    await expectRingOn(page, 'status-inspector-toggle');
    await page.getByTestId('status-inspector-toggle').click();
    // Opening the Inspector here leaves the image findings expanded above Chapter Overrides.
    await expectRingOn(page, 'trailing-page-2');
    await page.getByTestId('trailing-page-2').click();
    await page.getByTestId('inspector-nudge-apply').click();
    await expectRingOn(page, 'override-tune-6');
    await inspectOtherChapter(page, 'emptySheets');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');
    await expect(page.getByTestId('craft-inspector-close')).toBeInViewport({ ratio: 1 });
    await page.getByTestId('tutorial-next').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '7');
  });

  test('the Tune ring stays on a reachable control inside the Inspector wherever the reader scrolls', async ({ page }) => {
    await openTutorialBook(page, { width: 1280, height: 800 });
    await turnOnWidowGuard(page);
    await jumpToStep(page, 6);
    await expectRingOn(page, 'status-inspector-toggle');
    await page.getByTestId('status-inspector-toggle').click();
    await expectRingOn(page, 'trailing-page-2');
    await page.getByTestId('trailing-page-2').click();
    await page.getByTestId('inspector-nudge-apply').click();
    await expectRingOn(page, 'override-tune-6');
    const body = page.getByTestId('craft-inspector-body');
    // Collapsing a section above moves the changed chapters, and the reader then scrolls.
    await page.getByTestId('inspector-tab-trailing').click();
    const tune = page.locator('[data-tutorial-target="override-tune-6"]');
    for (const shown of [-40, 12, 40]) {
      const view = (await body.boundingBox())!;
      await body.hover();
      await page.mouse.wheel(0, (await tune.boundingBox())!.y - (view.y + view.height - shown));
      await expect.poll(async () => Math.abs(Math.round((await tune.boundingBox())!.y + shown - view.y - view.height)))
        .toBeLessThanOrEqual(1);
      const scrollTop = await body.evaluate((el) => el.scrollTop);
      const reachable = await tune.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const port = el.closest('[data-testid="craft-inspector-body"]')!.getBoundingClientRect();
        return r.top >= port.top && r.bottom <= port.bottom &&
          el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
      });
      expect(reachable, `Tune with ${shown}px in view`).toBe(shown === 40);
      await expectRingOn(page, reachable ? 'override-tune-6' : 'tutorial-next');
      expect(await body.evaluate((el) => el.scrollTop), `the ring keeps the reader's scroll (${shown}px)`).toBe(scrollTop);
      if (!reachable) continue;
      // The ring's line frames the visible part of Tune, inside the Inspector. Nothing clips the ring.
      const paint = await page.getByTestId('tutorial-ring').evaluate((ring) => {
        const r = ring.getBoundingClientRect();
        return { top: r.top, right: r.right, bottom: r.bottom, left: r.left, clip: ring.style.clipPath };
      });
      expect(paint.clip, 'the ring is not clipped').toBe('');
      expect(paint.top).toBeGreaterThanOrEqual(view.y - 0.5);
      expect(paint.bottom).toBeLessThanOrEqual(view.y + view.height + 0.5);
      expect(paint.left).toBeGreaterThanOrEqual(view.x - 0.5);
      expect(paint.right).toBeLessThanOrEqual(view.x + view.width + 0.5);
    }
  });

  test('Tighten spacing before seeing or previewing completes step 6 and leaves those two rows unticked', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    const studio = page.locator('[data-quire-studio]');
    await jumpToStep(page, 5);
    await exerciseWidows(page);
    await page.getByTestId('inspector-tab-trailing').click();
    await expect(page.getByTestId('inspector-nudge-apply')).toBeEnabled();
    await page.getByTestId('inspector-nudge-apply').click();
    await expect(page.getByTestId('inspector-tab-overrides')).toHaveAttribute('aria-expanded', 'true');
    await expect(page.locator('[data-testid^="override-row-"][data-tutorial-change]').first()).toBeInViewport();
    await page.getByTestId('craft-inspector-close').click();
    await expectRows(page, ['done', 'upcoming', 'upcoming', 'done']);
    await expectRingOn(page, 'tutorial-next');
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '7');

    // Returning to an already repaired book must not claim a fresh change or reopen the panel.
    await page.getByTestId('tutorial-prev').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '6');
    await expect(page.getByTestId('tutorial-result')).toContainText('No short chapter endings remain.');
    await expect(page.getByTestId('tutorial-result')).not.toContainText('→');
    await expectRingOn(page, 'tutorial-next');
    await expect(page.getByTestId('craft-inspector')).toHaveCount(0);
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(page.locator('[data-tutorial-change]')).toHaveCount(0);
    await page.getByTestId('craft-inspector-close').click();
    await page.getByTestId('tutorial-show-overrides').click();
    await expect(page.locator('[data-tutorial-change]')).toHaveCount(2);
    await expect(page.getByTestId('tutorial-result')).toContainText('Tune');
    await expect(page.getByTestId('tutorial-result')).not.toContainText('→');
  });

  test('after skipping imposition, Ctrl+K can find the print command and only a download completes the lesson', async ({ page }) => {
    test.setTimeout(180_000);
    await openTutorialBook(page, { width: 1366, height: 768 });
    const studio = page.locator('[data-quire-studio]');
    await jumpToStep(page, TUTORIAL_STEP_COUNT - 1);
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(TUTORIAL_STEP_COUNT));
    // A search that leads to a setting still takes the learner there, without earning a PDF.
    await expectRingOn(page, 'btn-command-palette');
    await page.keyboard.press('Control+k');
    const query = page.getByTestId('command-palette-input');
    await query.fill('trim size');
    await query.press('Enter');
    await expect(page.getByTestId('select-trim-preset-dialog')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
    await expectRingOn(page, 'btn-command-palette');
    await page.keyboard.press('Control+k');
    await query.fill('PDF');
    await page.getByTestId('palette-item-reading-pdf').click();
    await expectRingOn(page, 'preflight-dismiss');
    await expect(page.getByTestId('tutorial-locate')).toContainText('Close this check');
    await page.getByTestId('export-preflight-dialog').locator('[data-q-dialog-dismiss]').click();
    await expectRingOn(page, 'btn-command-palette');
    await page.keyboard.press('Control+k');
    await query.fill('PDF');
    await expectRingOn(page, 'palette-item-download-sheets');
    await query.press('Enter');
    await expectRingOn(page, 'preflight-download-anyway');
    const download = page.waitForEvent('download');
    await page.getByTestId('preflight-download-anyway').press('Enter');
    await download;
    await expectTutorialStepDone(page, 8);
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(TUTORIAL_STEP_COUNT + 1));
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    await expect(page.getByTestId('tutorial-title')).toBeFocused();
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(1);
    // On the finish card the top-bar toggle disappears too, just as it does after Keep exploring.
    await page.getByTestId('btn-tutorial').press('Enter');
    await expect(page.locator('[data-testid^="ribbon-tab-"][aria-selected="true"]')).toBeFocused();
  });

  test('a ribbon download completes the final lesson only after confirming the notes', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, 8);
    await expectRingOn(page, 'btn-command-palette');
    await openTab(page, 'print');
    const downloadButton = page.getByTestId('ribbon-impose-download');
    await downloadButton.click();
    await expectRingOn(page, 'preflight-download-anyway');
    await expectRows(page, ['upcoming', 'upcoming', 'current']);
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('export-preflight-dialog')).toHaveCount(0);
    await expectRingOn(page, 'btn-command-palette');
    await expectRows(page, ['current', 'upcoming', 'upcoming']);
    await expect(page.getByTestId('tutorial-result')).toHaveCount(0);
    await downloadButton.click();
    await expectRingOn(page, 'preflight-download-anyway');
    const download = page.waitForEvent('download');
    await page.getByTestId('preflight-download-anyway').click();
    await download;
    await expectRows(page, ['upcoming', 'upcoming', 'done']);
    await expectRingOn(page, 'tutorial-next');
    await page.getByTestId('tutorial-next').click();
    await expect(page.getByTestId('tutorial-finish')).toContainText('Your practice PDF is ready.');
  });

  test('reduced motion opens the finish card with no confetti and no horn', async ({ page }) => {
    test.setTimeout(180_000);
    const hornRequests: string[] = [];
    page.on('request', (req) => {
      if (/party-horn.*\.mp3/i.test(req.url())) hornRequests.push(req.url());
    });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, TUTORIAL_STEP_COUNT);
    await page.getByTestId('tutorial-next').click();
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(0);
    expect(hornRequests).toEqual([]);
  });

  test('the finish card ends the tutorial: closing it leaves nothing to resume', async ({ page }) => {
    test.setTimeout(180_000);
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, TUTORIAL_STEP_COUNT);
    await page.getByTestId('tutorial-next').click();
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    await closeTutorialGuide(page);
    await expect(page.getByTestId('btn-tutorial')).toHaveCount(0);
    const progress = await page.evaluate(() => JSON.parse(window.localStorage.getItem('quire.tutorial') ?? 'null'));
    expect(progress).toMatchObject({ v: 3, status: 'done', step: TUTORIAL_STEP_COUNT, total: TUTORIAL_STEP_COUNT });
  });

  test('returning to the bookshelf waits for busy work and yields to open dialogs', async ({ page }, testInfo) => {
    const id = (name: string) => page.getByTestId(name);
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, TUTORIAL_STEP_COUNT);
    await id('tutorial-next').click();
    const home = id('tutorial-finish-shelf');
    await expect(id('tutorial-finish')).not.toContainText('PDF');
    await expect(home).toBeEnabled();
    await id('ribbon-tab-design').click();
    // The download lesson already compiled this book. Change the layout to require a new pass.
    await id('switch-justify').click();
    await expect(id('ribbon-compile-book')).toBeEnabled();
    await whilePending(page, 'compile', () => id('ribbon-compile-book').click(), async () => {
      await expect(home).toBeDisabled();
      await expect(id('tutorial-finish-explore')).toBeEnabled();
    });
    await expect(home).toBeEnabled();
    await id('btn-settings').click();
    await expect(id('settings-dialog')).toBeVisible();
    await expect(home).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(home).toBeEnabled();
    await home.click();
    if (testInfo.project.name === 'local-native') await id('confirm-close-book').click();
    await expect(id('welcome-dropzone')).toBeVisible();
    await expect(id('welcome-import-file')).toBeVisible();
  });

  test('cancelling the intro confirms removal and restores both welcome choices', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await bootStudio(page);
    await id('welcome-tutorial-book').click();
    await id('tutorial-cancel').click({ timeout: 40_000 });
    await expect(id('tutorial-remove-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(id('tutorial-orientation')).toHaveAttribute('data-stage', 'intro');
    await expect(id('tutorial-cancel')).toBeFocused();
    await id('tutorial-cancel').click();
    await id('confirm-remove-tutorial').click();
    await expect(id('welcome-dropzone')).toHaveAttribute('data-landing-state', 'first-visit');
    await expect(id('welcome-tutorial-book')).toBeVisible();
    await expect(id('welcome-import-file')).toBeVisible();
    await expect(page.locator(TUTORIAL_GUIDE_SURFACES)).toHaveCount(0);
  });

  // The owner's crowded case: the Print tab sits between two tabs, on top of the ribbon.
  test('the ring hugs the Print tab and never crosses its neighbours or the ribbon, at Web wide, Web tight and Phone', async ({
    page,
  }) => {
    test.setTimeout(150_000);
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, 7);
    for (const viewport of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(viewport);
      await expectRingOn(page, 'ribbon-tab-print');
      await expect
        .poll(async () => {
          const fit = await ringFit(page, 'ribbon-tab-print');
          if (!fit) return 'no ring or tab';
          const { gaps, crossed } = fit;
          const off = Object.entries(gaps).filter(([, gap]) => gap < 0 || gap > 2);
          if (off.length > 0) return `not hugging: ${JSON.stringify(gaps)}`;
          if (crossed.length > 0) return `crosses ${crossed.join(', ')}`;
          if (gaps.left !== gaps.right || gaps.top !== gaps.bottom) return `uneven: ${JSON.stringify(gaps)}`;
          // The tab meets the ribbon below it, so the line runs inside the tab's foot.
          return gaps.bottom === 0 ? 'hugs' : `drops ${gaps.bottom}px into the ribbon`;
        }, { message: `ring on the Print tab at ${viewport.width}x${viewport.height}` })
        .toBe('hugs');
    }
  });

  test('the ring pings again every 3 s while its row waits and stops once its target is pressed', async ({ page }) => {
    test.setTimeout(120_000);
    await page.clock.install();
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, 7);
    await openTab(page, 'print');
    await expectRingOn(page, 'ribbon-impose-options');
    const ring = page.getByTestId('tutorial-ring');
    const locate = page.getByTestId('tutorial-locate');
    const shade = page.getByTestId('tutorial-shade');
    await expect(shade).toHaveCount(0);
    expect(await ring.evaluate((el) => getComputedStyle(el, '::after').animationIterationCount)).toBe('2');
    await pauseClock(page);

    // A second request restarts the same reminder. Neither the button nor the guide loses clicks.
    await locate.click();
    await page.clock.runFor(1200);
    await expect(shade).toHaveAttribute('data-mode', 'locate');
    const cycle = await ring.getAttribute('data-ping-cycle');
    await locate.click();
    await page.clock.runFor(1200);
    await expect(shade).toHaveCount(1);
    expect(await ring.getAttribute('data-ping-cycle')).not.toBe(cycle);
    await expectUncovered(page, 'ribbon-impose-options', 'ribbon-impose-options');
    await expectUncovered(page, 'tutorial-locate', 'tutorial-locate');
    await page.clock.runFor(DIM_MS - 1200);
    await expect(shade).toHaveCount(0);
    await expectRingOn(page, 'ribbon-impose-options');
    const pings = await pingsOver(page, 10_000);
    expect(pings.length).toBeGreaterThanOrEqual(3);
    for (let i = 1; i < pings.length; i += 1) {
      expect(pings[i]! - pings[i - 1]!).toBeGreaterThanOrEqual(RING_REPEAT_MS);
      expect(pings[i]! - pings[i - 1]!).toBeLessThanOrEqual(RING_REPEAT_MS + CLOCK_STEP_MS);
    }

    // A press on the button, held so it does not open the dialog yet, ends the repeats.
    const button = (await page.getByTestId('ribbon-impose-options').boundingBox())!;
    await page.mouse.move(button.x + button.width / 2, button.y + button.height / 2);
    await page.mouse.down();
    expect(await pingsOver(page, 10_000)).toEqual([]);
    await page.clock.resume();
    await page.mouse.up();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
  });

  test('the ring glides onto the print PDF command and ends on its fitted box, and pings there again after a press on the search input', async ({
    page,
  }) => {
    test.setTimeout(150_000);
    await page.clock.install();
    // Keeps every glide the ring runs.
    await page.addInitScript(() => {
      const animate = Element.prototype.animate;
      const glides: Animation[] = [];
      (window as unknown as { ringGlides: Animation[] }).ringGlides = glides;
      Element.prototype.animate = function (this: Element, frames, options) {
        const animation = animate.call(this, frames, options);
        if (this instanceof HTMLElement && this.dataset.testid === 'tutorial-ring') glides.push(animation);
        return animation;
      };
    });
    await openTutorialBook(page, { width: 1366, height: 768 });
    await jumpToStep(page, TUTORIAL_STEP_COUNT);
    await expectRingOn(page, 'btn-command-palette');
    await page.getByTestId('btn-command-palette').click();
    await expectRingOn(page, 'command-palette-input');
    const search = page.getByTestId('command-palette-input');
    await expect(search).toBeFocused();
    // The focused field paints a single line even when it also carries the guide.
    await expect(search).toHaveCSS('outline-style', 'solid');
    await expect(page.getByTestId('tutorial-ring')).toHaveCSS('border-color', 'rgba(0, 0, 0, 0)');
    await search.fill('PDF');
    await expectRingOn(page, 'palette-item-download-sheets');
    await expect(page.getByTestId('palette-item-download-sheets')).toHaveAttribute('aria-selected', 'true');
    // The glide's last frame is the box the ring rests on, so the ring never jumps when it ends.
    await expect
      .poll(() =>
        page.evaluate(() => {
          const ring = document.querySelector<HTMLElement>('[data-testid="tutorial-ring"]');
          const glide = (window as unknown as { ringGlides: Animation[] }).ringGlides.at(-1);
          if (!ring || !glide) return 'no glide';
          if (ring.getAnimations().length > 0) return 'gliding';
          const box = () => {
            const { top, left, width, height } = ring.getBoundingClientRect();
            return [top, left, width, height].map(Math.round).join(',');
          };
          const rest = box();
          // Back to the moment before the glide ended.
          glide.pause();
          glide.currentTime = Number(glide.effect!.getComputedTiming().endTime) - 0.01;
          const end = box();
          glide.cancel();
          return end === rest ? 'ends at rest' : `ends at ${end}, rests at ${rest}`;
        }),
      )
      .toBe('ends at rest');

    // Typing stops the input's repeats. When the command matches again under the same
    // instruction, the ring moves back to it and resumes pinging.
    const input = page.getByTestId('command-palette-input');
    await input.fill('zzz');
    await expectRingOn(page, 'command-palette-input');
    await input.click();
    await input.fill('PDF');
    await expectRingOn(page, 'palette-item-download-sheets');
    await pauseClock(page);
    expect((await pingsOver(page, RING_REPEAT_MS + 2 * CLOCK_STEP_MS)).length).toBeGreaterThan(0);

    // A request in a dialog still exposes the control with motion disabled.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.getByTestId('tutorial-locate').click();
    await page.clock.runFor(CLOCK_STEP_MS);
    const ring = page.getByTestId('tutorial-ring');
    await expect(page.getByTestId('tutorial-shade')).toHaveAttribute('data-mode', 'locate');
    await expectRingOn(page, 'palette-item-download-sheets');
    await expectUncovered(page, 'palette-item-download-sheets', 'palette-item-download-sheets');
    await expect(ring).not.toHaveCSS('box-shadow', 'none');
    expect(await ring.evaluate((el) => getComputedStyle(el, '::after').animationName)).toBe('none');
    expect(await pingsOver(page, Math.max(DIM_MS, RING_REPEAT_MS + 2 * CLOCK_STEP_MS))).toEqual([]);
    await expect(page.getByTestId('tutorial-shade')).toHaveCount(0);
    await page.clock.resume();
  });

  test('at 1024px the guide folds to a one-line strip under dialogs and pins above the open inspector', async ({ page }) => {
    await openTutorialBook(page, { width: 1024, height: 768 });
    const dock = page.getByTestId('tutorial-dock');
    const strip = page.getByTestId('tutorial-strip');
    await expect(dock).toBeVisible();
    await expectLayoutClean(page, 'step 1 rail at 1024');

    // Too narrow to keep a dialog beside the rail: the strip sits at the dialog's foot.
    await jumpToStep(page, 4);
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    await expect(strip).toBeVisible();
    await expect(dock).toHaveCount(0);
    const dialogBox = (await bookOptions.boundingBox())!;
    const footBox = (await strip.boundingBox())!;
    expect(dialogBox.y + dialogBox.height).toBeLessThanOrEqual(footBox.y + 1);
    expect(footBox.height).toBeLessThanOrEqual(48);
    await expectRingOn(page, 'options-section-heads');
    await page.getByTestId('options-section-heads').click();
    await expectRingOn(page, 'select-page-number-position');
    await expectQuietGuide(page, 'step 4 Book Options at 1024');
    await expectLayoutClean(page, 'step 4 Book Options at 1024');
    await page.getByTestId('book-options-close').click();
    await expect(dock).toBeVisible();

    // The inspector takes the right of the canvas; the guide stays docked as a card pinned above it.
    await jumpToStep(page, 5);
    await exerciseWidows(page);
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();
    const pin = inspector.getByTestId('tutorial-pin');
    await expect(pin).toBeVisible();
    await expect(strip).toHaveCount(0);
    await expect(dock).toHaveCount(0);
    await expectInside(pin, inspector);
    await expectPinnedTask(page, 'Open Short Trailing Pages.');
    await expectRingOn(page, 'inspector-tab-trailing');
    await page.getByTestId('inspector-tab-trailing').click();
    await expectRingOn(page, await firstShortPageLink(page));
    await expectQuietGuide(page, 'step 6 pin at 1024');
    await expectLayoutClean(page, 'step 6 pin at 1024');
    await pin.getByTestId('tutorial-next').press('Enter');
    await expect(dock.getByTestId('tutorial-title')).toBeFocused();
  });

  test('guided inspector actions stay reachable as the dock moves below the book', async ({ page }) => {
    await openTutorialBook(page, { width: 1024, height: 768 });
    await jumpToStep(page, 5);
    await exerciseWidows(page);
    await expect(page.getByTestId('tutorial-pin')).toBeVisible();
    await page.setViewportSize({ width: 760, height: 700 });
    await expect(page.getByTestId('tutorial-strip')).toBeVisible();

    const followRing = async (target: string) => {
      await expectRingOn(page, target);
      await expectUncovered(page, target, target);
      await page.getByTestId(target).click();
    };
    await followRing('inspector-tab-trailing');
    await followRing(await firstShortPageLink(page));
    await followRing('inspector-nudge-preview');
    await followRing('inspector-nudge-apply-previewed');
    await expect(page.locator('[data-testid^="override-row-"][data-tutorial-change]').first()).toBeInViewport();
    await inspectOtherChapter(page);
    await expectTutorialStepDone(page, 6);
    await expect(page.getByTestId('tutorial-dock')).toBeVisible();
  });

  test('the guide leads back to the marked paragraph and settings after detours, and never rings its own sheet', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 390, height: 844 });
    await jumpToStep(page, 2);
    await page.getByTestId('view-mode-edit').click();
    const marker = page.locator('[data-testid^="block-card-"]').first();
    await expect(marker.locator('textarea')).toHaveValue(new RegExp(MARKER_TEXT));
    await page.getByTestId('toggle-left-pane').click();
    const chapters = page.getByRole('treeitem');
    const chapterId = (await chapters.first().getAttribute('data-testid'))!;
    await chapters.nth(1).click();
    await expectRingOn(page, 'toggle-left-pane');
    await page.getByTestId('toggle-left-pane').click();
    await page.getByTestId('left-tab-physical').click();
    for (const control of ['left-tab-literary', chapterId]) {
      await expectRingOn(page, control);
      await page.getByTestId(control).click();
    }
    await expect(marker.locator('textarea')).toHaveValue(new RegExp(MARKER_TEXT));
    await expect(marker.locator('textarea')).toBeFocused();
    await marker.locator('textarea').blur();

    await jumpToStep(page, 7);
    await expectRingOn(page, 'ribbon-tab-print');
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-options').click();
    await expectRingOn(page, 'select-sewing-mode');
    await page.getByTestId('options-section-creep').click();
    await expectRingOn(page, 'options-section-marks');
    await page.getByTestId('options-section-marks').click();
    const toggle = page.getByTestId('tutorial-strip').getByTestId('tutorial-expand');
    for (const target of ['select-sewing-mode', 'impose-options-close']) {
      await expectRingOn(page, target);
      await toggle.click();
      await expect(toggle).toHaveAccessibleName('Fold tutorial');
      await expect(page.getByTestId('tutorial-ring')).toHaveCount(0);
      await toggle.press('Enter');
      await expectRingOn(page, target);
      if (target === 'select-sewing-mode') await pickOption(page, target, 'Signature centerfold');
    }
  });

  test('on a 390px phone the guide is a bottom dock, and a full-screen sheet keeps its strip at the foot', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 390, height: 844 });
    const dock = page.getByTestId('tutorial-dock');
    const strip = page.getByTestId('tutorial-strip');
    await expect(dock).toBeVisible();
    const dockBox = (await dock.boundingBox())!;
    const statusBox = (await page.getByTestId('status-bar').boundingBox())!;
    expect(dockBox.width).toBeGreaterThanOrEqual(389);
    expect(Math.abs(dockBox.y + dockBox.height - statusBox.y)).toBeLessThanOrEqual(1);
    await expectRingOn(page, 'btn-next-spread');
    await expectQuietGuide(page, 'phone dock');
    await expectLayoutClean(page, 'step 1 phone dock at 390');

    // An off-script detour must never frame an unrelated command over a hidden page turn.
    for (const [open, close] of [
      ['ribbon-tab-design', 'phone-ribbon-close'],
      ['toggle-left-pane', 'left-pane-close'],
    ]) {
      await page.getByTestId(open).click();
      await expectRingOn(page, close);
      await page.getByTestId(close).click();
      await expectRingOn(page, 'btn-next-spread');
    }

    // A phone ribbon command rings its tab until the tab's sheet shows it.
    await jumpToStep(page, 4);
    await expectRingOn(page, 'ribbon-tab-design');
    await openTab(page, 'design');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await expectRingOn(page, 'btn-more-typeset-options');
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    await expect(strip).toBeVisible();
    await expect(dock).toHaveCount(0);
    const sheetBox = (await bookOptions.boundingBox())!;
    const footBox = (await strip.boundingBox())!;
    expect(footBox.y + footBox.height).toBeGreaterThanOrEqual(843);
    expect(sheetBox.y + sheetBox.height).toBeLessThanOrEqual(footBox.y + 1);
    // A resize re-reveals the selected opener, but the guide still owns the next tab to press: it
    // scrolls that tab back a frame later, so the layout has to rest before it is measured.
    const heads = page.getByTestId('options-section-heads');
    for (const width of [390, 340, 390]) {
      await page.setViewportSize({ width, height: 844 });
      await settleBox(heads);
      await expectRingOn(page, 'options-section-heads');
      await expectInside(heads, bookOptions.getByRole('tablist'));
    }
    await heads.click();
    await expectRingOn(page, 'select-page-number-position');
    await expectQuietGuide(page, 'phone Book Options sheet');
    await expectLayoutClean(page, 'step 4 Book Options sheet at 390');
  });

  test('the preview, compiled spread and imposed sheet zoom at the pointer and drag without turning a page', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await closeTutorialGuide(page);
    const readout = page.getByTestId('zoom-readout');
    const exercise = async (stageId: string, paperId: string) => {
      const stage = page.getByTestId(stageId);
      const paper = page.getByTestId(paperId);
      await expect(paper).toBeVisible({ timeout: 40_000 });
      const rect = (await stage.boundingBox())!;
      const x = Math.round(rect.x + rect.width * 0.39);
      const y = Math.round(rect.y + rect.height * 0.42);
      await page.mouse.move(x, y);
      const zoomIn = async (key: 'Control' | 'Meta') => {
        const before = await readout.innerText();
        await page.keyboard.down(key);
        await page.mouse.wheel(0, -120);
        await page.keyboard.up(key);
        await expect(readout).not.toHaveText(before);
      };

      await zoomIn('Control');
      await zoomIn('Meta');
      await zoomIn('Control');
      await expect(stage).toHaveCSS('cursor', 'grab');
      const before = (await paper.boundingBox())!;
      await zoomIn('Control');
      const after = (await paper.boundingBox())!;
      expect(after.width).toBeGreaterThan(before.width);
      // The same point on the paper remains under the cursor, modulo scroll rounding.
      expect(Math.abs(after.x + ((x - before.x) / before.width) * after.width - x)).toBeLessThan(2);
      expect(Math.abs(after.y + ((y - before.y) / before.height) * after.height - y)).toBeLessThan(2);

      await page.mouse.down();
      await page.mouse.move(x - 43, y + 32, { steps: 4 });
      await expect(stage).toHaveCSS('cursor', 'grabbing');
      await page.mouse.up();
      await expect(stage).toHaveCSS('cursor', 'grab');
      const moved = (await paper.boundingBox())!;
      expect(moved.x - after.x).toBeCloseTo(-43, 0);
      expect(moved.y - after.y).toBeCloseTo(32, 0);
      const zoom = await readout.innerText();
      await page.mouse.wheel(0, 60);
      await expect.poll(async () => (await paper.boundingBox())!.y).toBeLessThan(moved.y);
      await expect(readout).toHaveText(zoom);
      await page.getByTestId('btn-zoom-fit').click();
      await expect(stage).not.toHaveCSS('cursor', 'grab');
    };

    await page.getByTestId('btn-next-spread').click();
    await exercise('svg-preview-stage', 'preview-svg-page-2');
    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    // Compiling from Quick Preview page 2 lands on the matching compiled chapter spread (pages 4-5).
    await expect(page.getByTestId('spread-page-4')).toBeVisible({ timeout: 40_000 });
    await exercise('spread-stage', 'spread-page-4');
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-view').click();
    await exercise('imposed-sheet-stage', 'imposed-side-4');
  });

  test('zooming on a paired sheet keeps the chosen side and steps from its actual width fit', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await closeTutorialGuide(page);
    await openTab(page, 'print');
    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await page.getByTestId('sheet-orientation-portrait').click();
    await page.getByTestId('ribbon-impose-view').click();
    const toolbar = page.getByTestId('imposed-toolbar');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-sides', 'both', { timeout: 40_000 });
    await page.getByTestId('imposed-side-2').hover();
    await page.keyboard.down('Control');
    await page.mouse.wheel(0, -120);
    await page.keyboard.up('Control');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-sides', 'one');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-side', 'back');
    await page.setViewportSize({ width: 1024, height: 768 });
    await page.getByTestId('btn-zoom-width').click();
    const pct = async () => Number.parseInt(await page.getByTestId('zoom-readout').innerText(), 10);
    const fitted = await pct();
    await page.getByTestId('btn-zoom-in').click();
    await expect.poll(pct).toBeGreaterThan(fitted);
  });

  test('Spread zoom keeps a solo page 1 centred in Quick Preview and Compiled Spread, and a double spread reachable', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await closeTutorialGuide(page);

    const preview = page.getByTestId('preview-toolbar');
    await expect(preview).toHaveAttribute('data-quire-spread-right-page', '1');
    await expectSoloPageFramedWhileZooming(page, 'svg-preview-stage', 'preview-svg-page-1');

    // Turning to pages 2-3 frames the spine; both facing pages stay in view at every zoom step.
    await page.getByTestId('btn-zoom-fit').click();
    await page.getByTestId('btn-next-spread').click();
    await expect(preview).toHaveAttribute('data-quire-spread-left-page', '2');
    for (let click = 1; click <= 4; click++) {
      await page.getByTestId('btn-zoom-in').click();
      await expect
        .poll(async () => {
          const { pages } = await stageFraming(page, 'svg-preview-stage', [
            'preview-svg-page-2',
            'preview-svg-page-3',
          ]);
          return pages.every((p) => p.shownRatio > 0.05);
        })
        .toBe(true);
    }

    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 40_000,
    });
    await expect(page.getByTestId('spread-stage')).toBeVisible();
    const spreadBar = page.getByTestId('spread-toolbar');
    // Compiling from Quick Preview spread 2-3 keeps the reader on the matching compiled spread (4-5).
    await expect(spreadBar).toHaveAttribute('data-quire-spread-left-page', '4');
    // Step back to solo page 1 to verify solo-page framing during zoom.
    await page.getByTestId('btn-prev-spread').click();
    await page.getByTestId('btn-prev-spread').click();
    await expect(spreadBar).toHaveAttribute('data-quire-spread-right-page', '1');
    await expectSoloPageFramedWhileZooming(page, 'spread-stage', 'spread-page-1');

    // At 1024x768, zooming in twice and zooming back out must never stall on a rounded step.
    await page.setViewportSize({ width: 1024, height: 768 });
    await page.getByTestId('btn-zoom-fit').click();
    const readout = page.getByTestId('zoom-readout');
    const parsePct = async () => Number.parseInt((await readout.innerText()).replace('%', ''), 10);
    await page.getByTestId('btn-zoom-in').click();
    const pct1 = await parsePct();
    await page.getByTestId('btn-zoom-in').click();
    const pct2 = await parsePct();
    expect(pct2).toBeGreaterThan(pct1);
    await page.getByTestId('btn-zoom-out').click();
    const pctBack = await parsePct();
    expect(pctBack).toBeLessThan(pct2);

    // At 760x700, opening the Craft Inspector keeps its close button inside the viewport.
    await page.setViewportSize({ width: 760, height: 700 });
    await page.getByTestId('status-inspector-toggle').click();
    const closeBtn = page.getByTestId('craft-inspector-close');
    await expect(closeBtn).toBeVisible();
    const closeBox = (await closeBtn.boundingBox())!;
    expect(closeBox.x + closeBox.width).toBeLessThanOrEqual(760);
    const inspAudit = await page.evaluate(() =>
      (
        window as unknown as {
          __quireAgent: { auditLayout: () => { clippedControls: unknown[] } };
        }
      ).__quireAgent.auditLayout(),
    );
    expect(inspAudit.clippedControls).toEqual([]);
    await closeBtn.click();
  });

  test('Left and Right navigate keyboard-focused tabs and view options, and turn pages after a click', async ({ page }) => {
    await bootStudio(page);
    const id = (name: string) => page.getByTestId(name);
    const move = async (key: string, target: string) => {
      await page.keyboard.press(key);
      await expect(id(target)).toBeFocused();
    };
    await id('input-import-file').setInputFiles({
      name: 'workshop.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(id('preview-svg-page-1')).toBeVisible();

    await id('view-mode-spread').click();
    await move('Shift+Tab', 'ribbon-tab-design');
    await move('ArrowRight', 'ribbon-tab-print');
    await expect(id('ribbon-tab-print')).toHaveAttribute('aria-selected', 'true');
    await id('btn-impose-from-canvas').click();
    const sheets = id('imposed-toolbar');
    await expect(sheets).toHaveAttribute('data-quire-sheet-side', 'front', { timeout: 40_000 });

    await id('ribbon-tab-print').click();
    await move('Tab', 'view-mode-imposed');
    await move('ArrowLeft', 'view-mode-spread');
    await expect(id('spread-page-1')).toBeVisible();
    await move('ArrowRight', 'view-mode-imposed');
    await expect(id('view-mode-imposed')).toBeChecked();
    await expect(sheets).toHaveAttribute('data-quire-sheet-side', 'front');

    // A click on the already focused option need not fire another focus event.
    await id('view-mode-imposed').click();
    await page.keyboard.press('ArrowRight');
    await expect(sheets).toHaveAttribute('data-quire-sheet-side', 'back');
    await page.keyboard.press('ArrowLeft');
    await expect(sheets).toHaveAttribute('data-quire-sheet-side', 'front');
    await move('Shift+Tab', 'ribbon-tab-print');
    await move('ArrowLeft', 'ribbon-tab-design');
    await expect(id('spread-page-1')).toBeVisible();
  });

  test('arrow keys turn pages after ribbon clicks, sidebar chapters navigate on every view, Ctrl+K finds RTL, and edge tooltips stay onscreen', async ({
    page,
  }) => {
    await bootStudio(page);
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'bindery-chronicles.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    const toolbar = page.getByTestId('preview-toolbar');
    const stage = page.getByTestId('svg-preview-stage');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    await expect(stage.locator('[data-testid^="preview-svg-page-"]')).toHaveCount(1);
    await expectInside(page.getByTestId('preview-svg-page-1'), stage);
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');

    // Hovering an edge button (top-left pane toggle) keeps the tooltip strictly inside the viewport.
    await page.getByTestId('toggle-left-pane').hover();
    const tip = page.getByTestId('hover-tooltip');
    await expect(tip).toBeVisible({ timeout: 2_000 });
    const tipBox = await tip.boundingBox();
    const vp = page.viewportSize()!;
    expect(tipBox && tipBox.x >= 4 && tipBox.x + tipBox.width <= vp.width - 4).toBe(true);

    // Click a ribbon switch AND a ribbon tab, then press ArrowRight -> must turn spread.
    await page.getByTestId('switch-hyphenate').click();
    await openTab(page, 'design');
    await page.keyboard.press('ArrowRight');
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await page.keyboard.press('ArrowLeft');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');

    // Ctrl+K Command Palette searches "rtl" and jumps straight to Page & Paper -> binding direction with Top Layer Spotlight!
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('rtl');
    await page.getByTestId('palette-item-direction').click();
    await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
    await expect(page.getByTestId('page-paper-preview')).toBeVisible();
    await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
    const spotlightTopLayer = await page
      .getByTestId('spotlight-beacon')
      .evaluate((el) => el.matches('[popover]:popover-open'));
    expect(spotlightTopLayer).toBe(true);
    await page.getByTestId('page-paper-dialog').getByRole('button', { name: 'Close' }).click();

    // Compiled book: sidebar chapters navigate across Spread (even re-clicking selected chapter!), Text, and Sheets!
    await page.getByTestId('ribbon-compile-book').click();
    const compiledToolbar = page.getByTestId('spread-toolbar');
    await expect(compiledToolbar).toHaveAttribute('data-quire-spread-right-page', '1', {
      timeout: 40_000,
    });
    await page.getByTestId('tree-node-2').click();
    const ch2Left = await compiledToolbar.getAttribute('data-quire-spread-left-page');
    const ch2Right = await compiledToolbar.getAttribute('data-quire-spread-right-page');
    expect(Number(ch2Left || ch2Right)).toBeGreaterThan(1);

    // Turn back one spread and re-click ALREADY-SELECTED Chapter 2 -> jumps back!
    await page.getByTestId('btn-prev-spread').click();
    await page.getByTestId('tree-node-2').click();
    await expect(compiledToolbar).toHaveAttribute('data-quire-spread-left-page', ch2Left ?? '');

    // Switch to Sheets view: it waits on the impose card (no auto-impose) until asked.
    await page.getByTestId('view-mode-imposed').click();
    await expect(page.getByTestId('imposed-empty-stage')).toBeVisible();
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);
    await page.getByTestId('btn-impose-from-canvas').click();
    // The sidebar lists the signatures in Sheets: a row stays in Sheets and opens its signature.
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    const signatureRows = page.getByTestId('left-pane-signatures').locator('[data-testid^="sig-jump-"]');
    await expect(signatureRows.nth(1)).toBeVisible();
    const lastSig = await signatureRows.count();
    await page.getByTestId(`sig-jump-${lastSig}`).click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
    await expect(page.getByTestId('imposed-toolbar')).toContainText(`Sig ${lastSig}`);
    await expect(page.getByTestId(`sig-jump-${lastSig}`)).toHaveAttribute('aria-current', 'true');
    await expect(page.getByTestId('sig-jump-1')).not.toHaveAttribute('aria-current', 'true');
  });

  test('a book that fails to import leaves a copyable diagnostic report, even with no book open', async ({
    page,
  }) => {
    await bootStudio(page);
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'broken-book.epub',
      mimeType: 'application/epub+zip',
      buffer: Buffer.from('this is not a zip archive'),
    });
    const toast = page.getByTestId('toast-danger');
    await expect(toast).toBeVisible();
    await expect(toast).not.toContainText('import_source');
    await page.getByTestId('toast-action-danger').click();

    const log = page.getByTestId('settings-problem-log');
    await expect(log).toContainText('Importing broken-book.epub');
    const reportDownload = page.waitForEvent('download');
    await page.getByTestId('settings-save-report').click();
    const report = await readFile((await (await reportDownload).path())!, 'utf8');
    expect(report).toContain('Book: none loaded');
    expect(report).toContain('Problems this session (1, newest first):');
    expect(report).toMatch(/engine: .+/);

    // Report Issue on GitHub opens the structured bug form prefilled with redacted diagnostics.
    const context = page.context();
    await context.route('https://github.com/**', (route) =>
      route.fulfill({ status: 200, contentType: 'text/plain', body: 'ok' }),
    );
    const issuePagePromise = context.waitForEvent('page');
    await page.getByTestId('settings-github-issues').click();
    const issuePage = await issuePagePromise;
    await issuePage.waitForURL(/^https:\/\/github\.com\//);
    const issueUrl = issuePage.url();
    await issuePage.close();
    await context.unroute('https://github.com/**');

    expect(issueUrl.length).toBeLessThanOrEqual(6_000);
    const parsed = new URL(issueUrl);
    expect(parsed.pathname).toMatch(/\/issues\/new$/);
    expect(parsed.searchParams.get('template')).toBe('bug_report.yml');
    expect(parsed.searchParams.get('version')).toMatch(/^\d{4}\.\d{2}\.\d{2}/);
    expect(['Browser (WASM)', 'Local Native']).toContain(parsed.searchParams.get('runtime'));
    expect(parsed.searchParams.get('environment')?.length).toBeGreaterThan(5);
    const issueDiag = parsed.searchParams.get('diagnostics') ?? '';
    expect(issueDiag).toContain('Problems this session: 1');
    expect(issueDiag).toContain('Book: none loaded');
    expect(issueUrl).not.toContain('broken-book.epub');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-last-toast',
      /Opened GitHub bug report/,
    );

    await page.getByTestId('settings-clear-problems').click();
    await expect(page.getByTestId('settings-diagnostics')).toContainText(
      'No problems recorded in this session.',
    );
  });

  test('oversize volumes get plain-language guidance and a one-click auto-split', async ({
    page,
  }) => {
    await bootStudio(page);
    const studio = page.locator('[data-quire-studio]');
    // ~490k words: over the 450k-word single-volume limit.
    const huge = buildSampleEpub({ title: 'The Endless Ledger', chapters: 48, paragraphsPerChapter: 200 });
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'endless-ledger.epub',
      mimeType: 'application/epub+zip',
      buffer: huge,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Endless Ledger', {
      timeout: 60_000,
    });

    const guidance = page.getByTestId('oversize-guidance');
    await expect(guidance).toBeVisible();
    await expect(guidance).toContainText(/Book 1 is too thick \(\d+% of the limit\)\. Split into ~\d+ books\./);

    // Compiling anyway surfaces bindery language, never raw MCP tool names.
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('toast-warn')).toContainText('Split it into physical books');
    await expect(studio).toHaveAttribute('data-quire-last-error', /too large for a single compile/);
    await expect(page.locator('body')).not.toContainText('set_physical_splits');

    // The notice's "Details" opens Settings → Diagnostics, which keeps the raw engine text.
    await page.getByTestId('toast-action-warn').click();
    await expect(page.getByTestId('settings-diagnostics')).toBeVisible();
    await expect(page.getByTestId('settings-problem-log')).toContainText('too large for a single compile');
    await expect(page.getByTestId('settings-problem-log')).not.toContainText('set_physical_splits');

    // Prefilling a GitHub issue with an open book must keep book counts and omit the book title.
    const context = page.context();
    await context.route('https://github.com/**', (route) =>
      route.fulfill({ status: 200, contentType: 'text/plain', body: 'ok' }),
    );
    const issuePagePromise = context.waitForEvent('page');
    await page.getByTestId('settings-github-issues').click();
    const issuePage = await issuePagePromise;
    await issuePage.waitForURL(/^https:\/\/github\.com\//);
    const openBookIssueUrl = issuePage.url();
    await issuePage.close();
    await context.unroute('https://github.com/**');
    expect(openBookIssueUrl).not.toContain('Endless');
    expect(openBookIssueUrl).not.toContain('Ledger');
    expect(new URL(openBookIssueUrl).searchParams.get('diagnostics')).toContain(
      'Book: EPUB · 48 chapters',
    );

    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // One click opens Split into Books with a suggested target; suggesting & applying clears the guidance.
    await page.getByTestId('oversize-split-books').click();
    await expect(page.getByTestId('split-books-dialog')).toBeVisible();
    const target = Number(await page.getByTestId('split-target-pages').inputValue());
    expect(target).toBeGreaterThan(260);
    await page.getByTestId('split-suggest').click();
    await page.getByTestId('confirm-split-books').click();
    await expect(guidance).toBeHidden({ timeout: 60_000 });
    await page.getByTestId('left-tab-physical').click();
    await expect(page.getByTestId('volume-card-2')).toBeVisible();
  });
});

/**
 * Records, frame by frame, each control the ring rests on, and returns the list so far without
 * repeats in a row. A dialog's close button reads as `exit`.
 */
async function traceRing(page: Page) {
  const trace = await page.evaluateHandle(() => {
    const seen: string[] = [];
    const sample = () => {
      const ring = document.querySelector<HTMLElement>('[data-testid="tutorial-ring"]');
      if (ring) {
        // The ring's own style is where it rests. Its painted box is still on the way in a glide.
        const { left, top, width, height } = ring.style;
        const rest = [left, top, width, height].map(Number.parseFloat);
        const controls = document.querySelectorAll<HTMLElement>('button, input, [role="combobox"], [role="tab"]');
        const on = Array.from(controls).find((el) => {
          const b = el.getBoundingClientRect();
          return b.width > 0 && [b.left, b.top, b.width, b.height].every((n, i) => Math.abs(n - rest[i]!) <= 5);
        });
        const name = on && (on.matches('[data-q-dialog-dismiss]') ? 'exit' : on.dataset.testid);
        if (name && name !== seen.at(-1)) seen.push(name);
      }
      requestAnimationFrame(sample);
    };
    sample();
    return seen;
  });
  return () => trace.evaluate((seen) => [...seen]);
}

test.describe('The translated opening fits the guide', () => {
  test.use({ locale: 'fr' });

  test('keeps both intro actions inside the compact rail and the view map visible on a short phone', async ({ page }) => {
    const dock = page.getByTestId('tutorial-dock');
    const next = dock.getByTestId('tutorial-next');
    await page.setViewportSize({ width: 1024, height: 768 });
    await bootStudio(page);
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(next).toHaveText('Commencer', { timeout: 40_000 });
    for (const width of [1024, 760, 1121, 1200, 1366, 320]) {
      await page.setViewportSize({ width, height: width === 320 ? 568 : 768 });
      for (const button of [dock.getByTestId('tutorial-cancel'), next]) {
        await expect(button).toBeInViewport({ ratio: 1 });
        await expectInside(button, dock);
      }
    }
    await next.click();
    await expect(dock.getByTestId('tutorial-orientation')).toHaveAttribute('data-stage', 'map');
    await expect(dock.locator('dd').last()).toBeInViewport({ ratio: 1 });
  });
});

test.describe('The ring waits for a control that is on its way', () => {
  // A service worker would answer for the held chunk.
  test.use({ serviceWorkers: 'block' });

  for (const viewport of [{ width: 1024, height: 768 }, { width: 390, height: 844 }]) {
    test(`at ${viewport.width}px it goes from Book Options to its field, and from Typeset to Next, with no stop between`, async ({
      page,
    }) => {
      test.setTimeout(120_000);
      const id = (name: string) => page.getByTestId(name);
      const phone = viewport.width < 700;
      const ring = id('tutorial-ring');
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      await page.route(/\/BookOptionsDialog(?:-[^/]+\.js|\.tsx)(?:\?.*)?$/, async (route) => {
        await gate;
        await route.continue();
      });
      const openTypeset = async () => {
        if (phone) await id('ribbon-tab-design').click();
      };

      try {
        await openTutorialBook(page, viewport);
        await jumpToStep(page, 4);
        await id('ribbon-tab-design').click();
        await expectRingOn(page, 'btn-more-typeset-options');
        const opening = await traceRing(page);
        await id('btn-more-typeset-options').click();
        // The slow load has drawn its close button, the one control a fallback could ring.
        await expect(id('loading-dialog').locator('[data-q-dialog-dismiss]')).toBeVisible();
        await expect(ring).toHaveCount(0);
        release();
        await expectRingOn(page, 'options-section-heads');
        expect(await opening()).toEqual(['btn-more-typeset-options', 'options-section-heads']);
      } finally {
        release();
      }

      await id('options-section-heads').click();
      await pickOption(page, 'select-page-number-position', 'Bottom outer');
      await expectRingOn(page, 'book-options-close');
      await id('book-options-close').click();
      await expect(id('typeset-craft-dialog')).toHaveCount(0);
      await openTypeset();
      await expectRingOn(page, 'ribbon-compile-book');
      const compiling = await traceRing(page);
      await whilePending(page, 'compile', () => id('ribbon-compile-book').click(), async () => {
        await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'compiling');
        await expect(ring).toHaveCount(0);
        if (phone) {
          // Leaving the wait for another dialog is a detour with a way back.
          await id('btn-settings').click();
          await expect(id('settings-dialog')).toBeVisible();
          await expect(ring).toHaveCount(1);
          await page.keyboard.press('Escape');
          await expect(id('settings-dialog')).toHaveCount(0);
          await expect(ring).toHaveCount(0);
        }
      });
      await expectRingOn(page, 'tutorial-next');
      const stops = await compiling();
      if (phone) {
        expect(stops.at(0)).toBe('ribbon-compile-book');
        expect(stops.at(-1)).toBe('tutorial-next');
        expect(stops).not.toContain('ribbon-tab-design');
      } else {
        expect(stops).toEqual(['ribbon-compile-book', 'tutorial-next']);
      }
    });
  }
});
