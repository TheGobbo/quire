import { readFile } from 'node:fs/promises';
import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { expectStill } from './helpers';

const SAMPLE_EPUB = buildSampleEpub();

async function expectInside(inner: Locator, outer: Locator) {
  const a = await inner.boundingBox();
  const b = await outer.boundingBox();
  expect(a && b).toBeTruthy();
  expect(a!.x).toBeGreaterThanOrEqual(b!.x - 1);
  expect(a!.y).toBeGreaterThanOrEqual(b!.y - 1);
  expect(a!.x + a!.width).toBeLessThanOrEqual(b!.x + b!.width + 1);
  expect(a!.y + a!.height).toBeLessThanOrEqual(b!.y + b!.height + 1);
}

/** Verifies the Guided Tour card sits completely inside the viewport with zero edge cropping. */
async function expectTourInViewport(page: Page, context: string) {
  const bounds = await page.evaluate(() => {
    const card = document.querySelector<HTMLElement>('[data-testid="tour-bar"]');
    if (!card) return null;
    const r = card.getBoundingClientRect();
    return {
      left: r.left,
      top: r.top,
      right: r.right,
      bottom: r.bottom,
      vw: window.innerWidth,
      vh: window.innerHeight,
      placement: card.dataset.placement ?? null,
    };
  });
  expect(bounds, `${context}: tour card visible`).not.toBeNull();
  expect(bounds!.left, `${context}: left edge inside viewport`).toBeGreaterThanOrEqual(-0.5);
  expect(bounds!.top, `${context}: top edge inside viewport`).toBeGreaterThanOrEqual(-0.5);
  expect(bounds!.right, `${context}: right edge inside viewport`).toBeLessThanOrEqual(bounds!.vw + 0.5);
  expect(bounds!.bottom, `${context}: bottom edge inside viewport`).toBeLessThanOrEqual(bounds!.vh + 0.5);
}

/**
 * Test ids of the navigation controls and the manuscript block in use (open in its editor or
 * focused) that the tour card overlaps. Each element counts by the part of it that its scroll
 * containers leave on screen.
 */
async function tourCardOverlaps(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const card = document.querySelector('[data-testid="tour-bar"]')?.getBoundingClientRect();
    if (!card) return ['tour-bar is missing'];
    const shownRect = (el: HTMLElement) => {
      let { left, top, right, bottom } = el.getBoundingClientRect();
      for (let parent = el.parentElement; parent; parent = parent.parentElement) {
        const style = getComputedStyle(parent);
        if (!/auto|scroll|hidden|clip/.test(`${style.overflowX} ${style.overflowY}`)) continue;
        const clip = parent.getBoundingClientRect();
        left = Math.max(left, clip.left);
        top = Math.max(top, clip.top);
        right = Math.min(right, clip.right);
        bottom = Math.min(bottom, clip.bottom);
      }
      return right > left && bottom > top ? { left, top, right, bottom } : null;
    };
    const guarded = document.querySelectorAll<HTMLElement>(
      [
        '[data-testid="left-tab-physical"]',
        '[data-testid="left-tab-literary"]',
        '[data-testid^="toggle-exclude-"]',
        '[data-testid^="block-card-"]:has([data-testid^="block-editor-"])',
        '[data-testid^="block-card-"]:focus-within',
      ].join(', '),
    );
    return [...guarded]
      .filter((el) => {
        const r = el.checkVisibility() ? shownRect(el) : null;
        return (
          r !== null &&
          r.left < card.right &&
          r.right > card.left &&
          r.top < card.bottom &&
          r.bottom > card.top
        );
      })
      .map((el) => el.dataset.testid ?? el.tagName);
  });
}

/** The settled tour card covers no control, dialog chrome, navigation tab, or manuscript text. */
async function expectTourCardClear(page: Page, context: string) {
  await expectStill(page.getByTestId('tour-bar'));
  await expectTourInViewport(page, context);
  const audit = await page.evaluate(() =>
    (
      window as unknown as {
        __quireAgent: {
          auditLayout: () => { overlayOverlaps: unknown[]; occludedControls: unknown[] };
        };
      }
    ).__quireAgent.auditLayout(),
  );
  expect(audit.occludedControls, `${context}: occluded controls`).toEqual([]);
  expect(audit.overlayOverlaps, `${context}: overlay overlaps`).toEqual([]);
  expect(await tourCardOverlaps(page), `${context}: tour card overlaps`).toEqual([]);
}

/** The tour card's placement data attributes and the boxes its layout is judged against. */
async function tourCardGeometry(page: Page) {
  return page.evaluate(() => {
    const card = document.querySelector<HTMLElement>('[data-testid="tour-bar"]')!;
    const c = card.getBoundingClientRect();
    const shown = (sel: string) =>
      [...document.querySelectorAll(sel)]
        .map((el) => el.getBoundingClientRect())
        .find((r) => r.width > 0 && r.height > 0) ?? null;
    return {
      placement: card.dataset.placement ?? null,
      arrowEdge: card.dataset.arrowEdge ?? null,
      arrow: parseFloat(getComputedStyle(card).getPropertyValue('--tour-arrow')),
      card: { left: c.left, top: c.top, right: c.right, bottom: c.bottom, width: c.width, height: c.height },
      ribbonBottom: shown('[data-testid^="ribbon-panel-"]')?.bottom ?? null,
      paneRight: shown('[data-testid="left-pane"]')?.right ?? null,
      vw: window.innerWidth,
      vh: window.innerHeight,
    };
  });
}

async function bootStudio(page: Page) {
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

/** Tutorial book open on Quick Preview page 1 at `viewport`, tour still running on step 1. */
async function openTutorialBook(page: Page, viewport: { width: number; height: number }) {
  await page.setViewportSize(viewport);
  await bootStudio(page);
  await page.getByTestId('welcome-tutorial-book').click();
  await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
  await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '1');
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

test.describe('Tutorial Mode, fitted spreads, command palette & UX polish', () => {
  test('10-step Canterville Ghost tutorial stays crisp above dialogs, Back restores beacon, Smart Typography jumps to block, Impose Options, Signature Map & Quick Find complete their steps', async ({
    page,
  }) => {
    await bootStudio(page);
    const studio = page.locator('[data-quire-studio]');

    // Welcome screen opens The Canterville Ghost on Step 1.
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '1');
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    // One calm footer on every step: Back (disabled on step 1) and Next. No "do it for me" buttons.
    await expect(page.getByTestId('tour-prev')).toBeDisabled();
    await expect(page.getByTestId('tour-next')).toHaveText('Next');
    await expect(page.locator('[data-testid^="tour-action-"]')).toHaveCount(0);

    // Step 1: click real Next Spread -> turns spread & auto-advances to Step 2.
    const toolbar = page.getByTestId('preview-toolbar');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');
    await page.getByTestId('btn-next-spread').click();
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2', {
      timeout: 5_000,
    });

    // Step 2: switch to Text -> image blocks are non-editable cards (P0 guard!), delete REMOVE ME & save -> side-by-side Smart Typography (last card unblocked!) -> apply -> Step 3.
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const imgCard = page.locator('[data-testid^="image-block-card-"]').first();
    await expect(imgCard).toBeVisible();
    await expect(imgCard.locator('textarea')).toHaveCount(0);
    // An inline image can be kept with the paragraph that follows it.
    const imgBlockKey = (await imgCard.getAttribute('data-testid'))!.replace('image-block-card-', '');
    await expect(page.getByTestId(`keep-with-next-${imgBlockKey}`)).toBeEnabled();

    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    await expect(firstBlock).toHaveValue(/REMOVE ME/);
    // Normal tutorial path (after Next Spread -> Text): REMOVE ME block must sit cleanly below
    // the sticky chapter header, hide the dead Close button while clean, and keep focus on Discard.
    await expect
      .poll(async () =>
        page.evaluate(() => {
          const header = document.querySelector<HTMLElement>('[data-sticky-header]');
          const card = document.querySelector<HTMLElement>('[data-testid^="block-card-"]');
          if (!header || !card) return -999;
          return Math.round(card.getBoundingClientRect().top - header.getBoundingClientRect().bottom);
        }),
      )
      .toBeGreaterThanOrEqual(0);
    await expect(page.locator('[data-testid^="cancel-block-"]')).toHaveCount(0);
    const original = await firstBlock.inputValue();
    await firstBlock.fill(`${original} temp`);
    await page.locator('[data-testid^="cancel-block-"]').first().click();
    await expect(firstBlock).toHaveValue(original);
    await expect(page.locator(':focus')).toHaveAttribute('data-testid', /^block-editor-/);
    await firstBlock.fill(original.replace('REMOVE ME ', ''));
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(page.locator('[data-testid^="block-prose-"]').first()).not.toContainText(
      /REMOVE ME/,
    );

    await page.getByTestId('ribbon-smart-typography').click();
    const smartPanel = page.getByTestId('smart-typography-dialog');
    await expect(smartPanel).toBeVisible();
    // Auto-diff appears immediately, grouped by chapter; the chapter being edited opens on its
    // Now/New cards, and clicking the LAST card is unblocked by the tour!
    await expect(smartPanel).toContainText(/\d+ changes/);
    await expect(smartPanel).toContainText(/Chapter/i);
    await smartPanel.locator('[data-testid^="diff-card-"]').last().click();
    // A chapter-only pass completes the step too, and the panel stays open for the next chapter.
    await page.getByTestId('smart-scope-current').click();
    await expect(smartPanel).toContainText(/\d+ changes/);
    await page.getByTestId('btn-smart-apply').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '3', {
      timeout: 5_000,
    });
    await expect(smartPanel).toBeVisible();
    // The whole-book pass curls the rest and closes the panel.
    await page.getByTestId('smart-scope-current').click();
    await page.getByTestId('btn-smart-apply').click();
    await expect(smartPanel).toBeHidden();

    // Clicking Back returns to Step 2, keeps the beacon ring lit, and MUST NOT bounce back to Step 3!
    await page.getByTestId('tour-prev').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2');
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    // A bounce starts as a celebration of the already-finished step; a settled card without one
    // stays on Step 2.
    await expectStill(page.getByTestId('tour-bar'));
    await expect(page.getByTestId('tour-bar')).not.toHaveAttribute('data-celebrating', 'true');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2');
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '3');

    // Step 3: Structure -> open Rename dialog and verify tour stays in Top Layer above the dialog backdrop,
    // ringing the dialog's exit (Save) with the card pointing at it.
    await page.getByTestId('ribbon-tab-structure').click();
    // The card beside the draft row in the sidebar faces it: its arrow sits on the left edge,
    // level with the row's centre, and the card stays off the sidebar.
    const draftRow = page.locator('[data-testid^="tree-node-"]', { hasText: '(draft)' }).first();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-placement', 'right');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-arrow-edge', 'left');
    await expectStill(page.getByTestId('tour-bar'));
    {
      const row = (await draftRow.boundingBox())!;
      const g = await tourCardGeometry(page);
      expect(Math.abs(g.card.top + g.arrow - (row.y + row.height / 2))).toBeLessThanOrEqual(1);
      expect(g.card.left).toBeGreaterThanOrEqual(row.x + row.width);
      expect(g.card.left).toBeGreaterThanOrEqual(g.paneRight! - 0.5);
    }
    await page.getByTestId('ribbon-rename-node').click();
    await expect(page.getByTestId('rename-node-dialog')).toBeVisible();
    const tourInTopLayer = await page
      .getByTestId('tour-bar')
      .evaluate((el) => Boolean(el.closest('[popover]:popover-open')));
    expect(tourInTopLayer).toBe(true);
    const beacon = page.getByTestId('tour-beacon');
    await expect(beacon).toBeVisible();
    await expect(page.getByTestId('tour-bar')).not.toHaveAttribute('data-placement', 'corner');
    const saveButton = page.getByTestId('confirm-rename-node');
    // The ring glides into place, so poll until it surrounds the Save button.
    await expect
      .poll(async () => {
        const save = await saveButton.boundingBox();
        const ring = await beacon.boundingBox();
        return Boolean(
          save &&
            ring &&
            ring.x <= save.x &&
            ring.y <= save.y &&
            ring.x + ring.width >= save.x + save.width &&
            ring.y + ring.height >= save.y + save.height,
        );
      })
      .toBe(true);
    // Clicking the tour card never closes the dialog.
    await page.getByTestId('tour-title').click();
    await expect(page.getByTestId('rename-node-dialog')).toBeVisible();
    await page.getByTestId('rename-node-dialog').getByRole('button', { name: 'Cancel' }).click();

    // Rename the draft chapter through the real dialog.
    await page.locator('[data-testid^="tree-node-"]', { hasText: '(draft)' }).first().click();
    await page.getByTestId('ribbon-rename-node').click();
    const renameTitle = page.getByTestId('rename-node-title');
    await renameTitle.fill((await renameTitle.inputValue()).replace(/\s*\(draft\)/i, ''));
    await page.getByTestId('confirm-rename-node').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-celebrating', 'true');
    await expectStill(page.getByTestId('tour-bar'));
    await expectTourInViewport(page, 'step 3 celebration after rename dialog');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '4', {
      timeout: 5_000,
    });

    // Step 4: Typeset -> Book Options (tour docks cleanly above xl dialog; Headers clickable; real TOC chapters; independent Binding vs Text flow) -> Compile Book -> Step 5.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await page.getByTestId('switch-headers').click();
    await page.getByTestId('switch-toc-enabled').click();
    await expect(page.getByTestId('book-options-preview')).toContainText(/Chapter I/i);
    await page.getByTestId('switch-toc-enabled').click();
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close' }).click();
    await expectTourInViewport(page, 'step 4 immediately after closing Book Options');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '5', {
      timeout: 5_000,
    });

    // Step 5: Spacious Illustrations Studio preview -> close -> auto-advances to Step 6.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    await expect(page.getByTestId('image-page-preview')).toBeVisible();
    await page.getByTestId('images-dialog').getByRole('radio', { name: 'Plate' }).click();
    await expect(page.getByTestId('image-page-preview')).toHaveAttribute(
      'data-placement',
      'full_page_plate',
    );
    await page.getByTestId('images-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-celebrating', 'true');
    await expectStill(page.getByTestId('tour-bar'));
    await expectTourInViewport(page, 'step 5 celebration after Images dialog');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '6', {
      timeout: 5_000,
    });
    await expectTourInViewport(page, 'step 6 arrival after Images celebration');

    // Step 6: Impose Sheets -> Impose Options -> Signatures Map (Text / Blank / Flyleaf), blank placement & flyleaves work live!
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('imposed-warnings-banner')).toHaveCount(0);
    // Imposing alone does not finish the step: Impose Options and the Signatures Map are still to be opened.
    await expect(page.getByTestId('tour-done-badge')).toHaveCount(0);

    // Toggling an imposition mark auto-reimposes in place without resetting to an empty prompt.
    await page.getByTestId('switch-fold-marks').click();
    await expect(page.getByTestId('imposed-empty-stage')).toHaveCount(0);
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 20_000 });

    // Impose Options gets its own guidance (never the generic "Close the dialog" hint), and
    // turning sewing marks on scrolls the station fields it reveals into view.
    await page.getByTestId('ribbon-impose-options').click();
    const imposeOptions = page.getByTestId('impose-options-dialog');
    await expect(imposeOptions).toBeVisible();
    await expect(page.getByTestId('tour-body')).toContainText('Sewing station marks');
    await page.getByTestId('select-sewing-mode').click();
    await page.getByRole('option', { name: /Outside spine/i }).click();
    await expect(page.getByTestId('input-sewing-stations')).toBeInViewport({ ratio: 1 });
    await imposeOptions.getByRole('button', { name: 'Close' }).last().click();
    await expect(imposeOptions).toBeHidden();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 20_000 });
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '6');
    await expect(page.getByTestId('tour-done-badge')).toHaveCount(0);

    // Add 1 front flyleaf in the Signatures Map and verify it reflects 2 flyleaf pages live.
    await page.getByTestId('ribbon-signatures-map').click();
    const sigMap = page.getByTestId('signatures-dialog');
    await expect(sigMap).toBeVisible();
    // With the map open the tour docks to it and rings its exit button.
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-docked', 'true');
    const legend = page.getByTestId('sig-dialog-legend');
    await expect(legend).toContainText(/Flyleaf/i);
    const frontFly = page.getByTestId('sig-dialog-front-flyleaves');
    await frontFly.fill('1');
    await frontFly.press('Enter');
    await expect(legend).toContainText(/Flyleaf \(2\)/i, { timeout: 20_000 });
    await sigMap.getByRole('button', { name: 'Close' }).last().click();
    await expect(sigMap).toBeHidden();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-celebrating', 'true');
    await expectStill(page.getByTestId('tour-bar'));
    await expectTourInViewport(page, 'step 6 celebration after Signatures Map');
    // Closing the map completes the step and the tour moves on by itself to the views (Step 7).
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '7', {
      timeout: 5_000,
    });
    await expectTourInViewport(page, 'step 7 arrival after Signatures Map');

    // Non-printing fold guides show while Guides is on, and the pill toggle hides them.
    const foldGuides = page.getByTestId('sheet-fold-guides');
    await expect(foldGuides).toHaveCount(1);
    await expect(foldGuides).toBeVisible();
    await expect(foldGuides.locator('line')).not.toHaveCount(0);
    await page.getByTestId('toggle-print-guides').click();
    await expect(foldGuides).toHaveCount(0);
    await page.getByTestId('toggle-print-guides').click();
    await expect(foldGuides).toHaveCount(1);

    // Step 7: Sheets is already showing; once Text and Spread were seen too the tour moves on.
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '7');
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '8', {
      timeout: 5_000,
    });

    // Step 8: highlights live status telemetry separately from Craft Inspector; completes once closed.
    await expect(page.getByTestId('tour-done-badge')).toHaveCount(0);
    await expect(page.getByTestId('tour-info-beacon')).toBeVisible();
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '8');
    await expect(page.getByTestId('tour-info-beacon')).toHaveCount(0);
    await page.getByTestId('craft-inspector-close').click();
    await expect(page.getByTestId('craft-inspector')).toBeHidden();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '9', {
      timeout: 5_000,
    });

    // Tour card clears the open Impose ribbon panel vertically instead of covering ribbon controls.
    await page.getByTestId('ribbon-tab-impose').click();
    await expect
      .poll(async () => {
        const ribbonBox = await page.getByTestId('ribbon-panel-impose').boundingBox();
        const tourBox = await page.getByTestId('tour-bar').boundingBox();
        return Boolean(ribbonBox && tourBox && tourBox.y >= ribbonBox.y + ribbonBox.height - 1);
      })
      .toBe(true);

    // Clicking Download Sheets PDF with active craft warnings opens the Preflight dialog.
    await page.getByTestId('ribbon-impose-download').click();
    await expect(page.getByTestId('export-preflight-dialog')).toBeVisible();
    await page.getByTestId('preflight-inspect').click();
    await expect(page.getByTestId('export-preflight-dialog')).toBeHidden();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();

    // Step 9: Save .quire (File tab) -> Step 10: Quick Find.
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '9');
    await page.getByTestId('ribbon-tab-file').click();
    const hornResponsePromise = page.waitForResponse((res) =>
      /\/assets\/party-horn-[^/]+\.mp3$/i.test(new URL(res.url()).pathname),
    );
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '10');
    const hornResponse = await hornResponsePromise;
    expect(hornResponse.status()).toBe(200);
    expect(hornResponse.headers()['content-type']).toMatch(/^audio\/mpeg\b/i);
    const finish = page.getByTestId('tour-next');
    await expect(finish).toHaveText('Finish');

    // Step 10 is not done on arrival: it rings the Quick Find button until a search is typed.
    await expect(page.getByTestId('tour-done-badge')).toHaveCount(0);
    await expect(finish).toHaveAttribute('data-q-variant', 'secondary');
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await page.getByTestId('btn-command-palette').click();
    const palette = page.getByTestId('command-palette');
    await expect(palette).toBeVisible();
    // The open palette gets its own guidance, and the tour never takes the keyboard from it.
    await expect(page.getByTestId('tour-body')).toContainText('Type a setting');
    const paletteInput = page.getByTestId('command-palette-input');
    await expect(paletteInput).toBeFocused();
    await page.keyboard.type('sewing');
    await expect(paletteInput).toHaveValue('sewing');
    await expect(page.getByTestId('palette-item-sewing-marks')).toBeVisible();
    // Searching completes the step: Done badge, Finish highlighted, palette still usable.
    await expect(page.getByTestId('tour-done-badge')).toBeVisible();
    await expect(finish).toHaveAttribute('data-q-variant', 'primary');
    await page.keyboard.press('Escape');
    await expect(palette).toBeHidden();
    await expect(page.getByTestId('tour-done-badge')).toBeVisible();
    // With nothing left to point at, the last card sits centred in the viewport with no arrow.
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-placement', 'center');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-arrow-edge', 'none');
    await expect(page.getByTestId('tour-beacon')).toHaveCount(0);
    await expectStill(page.getByTestId('tour-bar'));
    {
      const g = await tourCardGeometry(page);
      expect(Math.abs(g.card.left + g.card.width / 2 - g.vw / 2)).toBeLessThanOrEqual(1);
      expect(Math.abs(g.card.top + g.card.height / 2 - g.vh / 2)).toBeLessThanOrEqual(1);
    }
    await finish.click();
    const burst = page.getByTestId('tour-finish-burst');
    await expect(burst).toBeVisible();
    expect(await burst.evaluate((el) => el.tagName.toLowerCase())).toBe('canvas');
    await expect(page.getByTestId('tour-bar')).toBeHidden();
    await expect(studio).toHaveAttribute('data-quire-tour-step', '');
    // Canvas burst sits in the Top Layer with pointer-events: none and must add zero audit issues.
    const burstAudit = await page.evaluate(() =>
      (
        window as unknown as {
          __quireAgent: {
            auditLayout: () => {
              overlayOverlaps: unknown[];
              occludedControls: unknown[];
              horizontalOverflows: unknown[];
              runtimeErrors: unknown[];
            };
          };
        }
      ).__quireAgent.auditLayout(),
    );
    expect(burstAudit.overlayOverlaps).toEqual([]);
    expect(burstAudit.occludedControls).toEqual([]);
    expect(burstAudit.horizontalOverflows).toEqual([]);
    expect(burstAudit.runtimeErrors).toEqual([]);
    await expect(burst).toBeHidden({ timeout: 4_500 });
  });

  for (const viewport of [
    { width: 1366, height: 768 },
    { width: 1024, height: 768 },
  ]) {
    test(`tour Step 2 card floats clear of the navigation pane and the paragraph in use, then right under the ribbon for Smart Typography, at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openTutorialBook(page, viewport);
      const tour = page.getByTestId('tour-bar');
      await page.getByTestId('btn-next-spread').click();
      await expect(tour).toHaveAttribute('data-quire-tour-step', '2', { timeout: 5_000 });

      // Text view: the card points at the paragraph to fix.
      await page.getByTestId('view-mode-edit').click();
      await expect(page.getByTestId('text-edit-view')).toBeVisible();
      const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
      await expect(firstBlock).toHaveValue(/REMOVE ME/);
      await expectTourCardClear(page, 'step 2 on the paragraph to fix');
      await expect(tour).not.toHaveAttribute('data-placement', 'banner');

      // While the fix is unsaved, the card points at the block's Save button.
      await firstBlock.fill((await firstBlock.inputValue()).replace('REMOVE ME ', ''));
      await expectTourCardClear(page, 'step 2 on the Save button');
      await expect(tour).not.toHaveAttribute('data-placement', 'banner');

      // After the save, the card points at Smart Typography in the ribbon.
      await page.locator('[data-testid^="save-block-"]').first().click();
      await expect(page.locator('[data-testid^="block-prose-"]').first()).not.toContainText(
        /REMOVE ME/,
      );
      await expect(tour).toHaveAttribute('data-quire-tour-step', '2');
      const smart = page.getByTestId('ribbon-smart-typography');
      await expect
        .poll(async () => {
          const ring = await page.getByTestId('tour-beacon').boundingBox();
          const btn = await smart.boundingBox();
          return Boolean(ring && btn && ring.x <= btn.x && ring.x + ring.width >= btn.x + btn.width);
        })
        .toBe(true);
      // The card sits right under the ribbon, over the canvas and off the navigation pane, with
      // its arrow on the top edge as close to the button as that edge allows. Staying that close
      // to its target, it may cover the start of the paragraph just saved, and only that: the
      // pointer moves onto the card, as a reader's does, and the paragraph tools fade out.
      await expectStill(tour);
      await page.getByTestId('tour-title').hover();
      await expectStill(tour);
      await expect(tour).toHaveAttribute('data-placement', 'below');
      await expect(tour).toHaveAttribute('data-arrow-edge', 'top');
      const g = await tourCardGeometry(page);
      expect(Math.abs(g.card.top - (g.ribbonBottom! + 14)), 'card right under the ribbon').toBeLessThanOrEqual(1);
      expect(g.card.left, 'card off the navigation pane').toBeGreaterThanOrEqual(g.paneRight! + 13);
      const btn = (await smart.boundingBox())!;
      const toward = Math.min(Math.max(20, btn.x + btn.width / 2 - g.card.left), g.card.width - 20);
      expect(Math.abs(g.arrow - toward), 'arrow toward Smart Typography').toBeLessThanOrEqual(1);
      await expectTourInViewport(page, 'step 2 on Smart Typography');
      const audit = await page.evaluate(() =>
        (
          window as unknown as {
            __quireAgent: {
              auditLayout: () => {
                overlayOverlaps: unknown[];
                occludedControls: Array<{ testId?: string }>;
              };
            };
          }
        ).__quireAgent.auditLayout(),
      );
      const savedParagraph = /^block-card-\d+-0$/;
      expect(audit.occludedControls.filter((c) => !savedParagraph.test(c.testId ?? ''))).toEqual([]);
      expect(audit.overlayOverlaps).toEqual([]);
      expect((await tourCardOverlaps(page)).filter((id) => !savedParagraph.test(id))).toEqual([]);
    });
  }

  for (const viewport of [
    { width: 1366, height: 768 },
    { width: 1024, height: 768 },
    { width: 900, height: 700 },
    { width: 760, height: 700 },
  ]) {
    test(`tour Step 8 card stays off the Impose button, the navigation pane and the ribbon in an un-imposed Sheets view at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openTutorialBook(page, viewport);
      const tour = page.getByTestId('tour-bar');
      for (let step = 2; step <= 8; step++) {
        await page.getByTestId('tour-next').click();
        await expect(tour).toHaveAttribute('data-quire-tour-step', String(step));
      }
      await page.getByTestId('view-mode-imposed').click();
      await expect(page.getByTestId('btn-impose-from-canvas')).toBeVisible();
      await expectStill(tour);
      await expectTourInViewport(page, 'step 8 over an un-imposed Sheets view');

      // Shared area, in square pixels, of the card and each region it must leave free.
      const covered = await page.evaluate(() => {
        const card = document.querySelector('[data-testid="tour-bar"]')!.getBoundingClientRect();
        const area = (selector: string) => {
          let total = 0;
          for (const el of document.querySelectorAll(selector)) {
            const r = el.getBoundingClientRect();
            total +=
              Math.max(0, Math.min(card.right, r.right) - Math.max(card.left, r.left)) *
              Math.max(0, Math.min(card.bottom, r.bottom) - Math.max(card.top, r.top));
          }
          return total;
        };
        return {
          emptyCard: area('[data-q-empty-card]'),
          imposeButton: area('[data-testid="btn-impose-from-canvas"]'),
          leftPane: area('[data-testid="left-pane"]'),
          ribbon: area('[data-testid^="ribbon-panel-"]'),
        };
      });
      expect(covered).toEqual({ emptyCard: 0, imposeButton: 0, leftPane: 0, ribbon: 0 });
      // The button the card stepped off still takes a real click.
      await page.getByTestId('btn-impose-from-canvas').click({ trial: true });
    });
  }

  for (const close of ['close button', 'Escape'] as const) {
    test(`closing the tour with the ${close} on its last step finishes it like Finish`, async ({ page }) => {
      await openTutorialBook(page, { width: 1366, height: 860 });
      const tour = page.getByTestId('tour-bar');
      for (let step = 2; step <= 10; step++) {
        await page.getByTestId('tour-next').click();
        await expect(tour).toHaveAttribute('data-quire-tour-step', String(step));
      }
      await expect(page.getByTestId('tour-next')).toHaveText('Finish');
      if (close === 'Escape') await page.keyboard.press('Escape');
      else await page.getByTestId('tour-exit').click();
      await expect(page.getByTestId('tour-finish-burst')).toBeVisible();
      await expect(tour).toBeHidden();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tour-step', '');
      await expect
        .poll(() =>
          page.evaluate(
            () =>
              (
                window as unknown as { __quireAgent: { getCraftTelemetry: () => { lastToast: string | null } } }
              ).__quireAgent.getCraftTelemetry().lastToast,
          ),
        )
        .toMatch(/^Tutorial complete/);
    });
  }

  test('closing the tour before its last step only exits it', async ({ page }) => {
    await openTutorialBook(page, { width: 1366, height: 860 });
    const tour = page.getByTestId('tour-bar');
    await page.getByTestId('tour-next').click();
    await expect(tour).toHaveAttribute('data-quire-tour-step', '2');
    await page.getByTestId('tour-exit').click();
    await expect(tour).toBeHidden();
    await expect(page.getByTestId('tour-finish-burst')).toHaveCount(0);
    expect(
      await page.evaluate(
        () =>
          (
            window as unknown as { __quireAgent: { getCraftTelemetry: () => { lastToast: string | null } } }
          ).__quireAgent.getCraftTelemetry().lastToast,
      ),
    ).not.toMatch(/^Tutorial complete/);
  });

  test('Guided Tour skips finish confetti when prefers-reduced-motion is enabled', async ({
    page,
  }) => {
    const hornRequests: string[] = [];
    page.on('request', (req) => {
      if (/party-horn.*\.mp3/i.test(req.url())) hornRequests.push(req.url());
    });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openTutorialBook(page, { width: 1366, height: 768 });
    const tour = page.getByTestId('tour-bar');
    for (let step = 2; step <= 10; step++) {
      await page.getByTestId('tour-next').click();
      await expect(tour).toHaveAttribute('data-quire-tour-step', String(step));
    }
    await page.getByTestId('tour-next').click();
    await expect(tour).toBeHidden();
    await expect(page.getByTestId('tour-finish-burst')).toHaveCount(0);
    expect(hornRequests).toEqual([]);
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-last-toast',
      /Tutorial complete/i,
    );
  });

  test('Spread zoom keeps a solo page 1 centred in Quick Preview and Compiled Spread, and a double spread reachable', async ({
    page,
  }) => {
    await openTutorialBook(page, { width: 1366, height: 768 });
    await page.getByTestId('tour-exit').click();
    await expect(page.getByTestId('tour-bar')).toBeHidden();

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

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 40_000,
    });
    await expect(page.getByTestId('spread-stage')).toBeVisible();
    const spreadBar = page.getByTestId('spread-toolbar');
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

  // Desktop viewports keep the floating card in a lane right of the dialog; at the full-screen
  // sheet breakpoint (`<= 1120px` wide or `<= 700px` tall) it docks as a banner above the sheet.
  for (const { viewport, placement, where } of [
    { viewport: { width: 1366, height: 768 }, placement: 'right', where: 'right of' },
    { viewport: { width: 1024, height: 768 }, placement: 'banner', where: 'as a banner over' },
  ]) {
    test(`Guided Tour docks ${where} live-preview dialogs at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      test.setTimeout(180_000);
      await openTutorialBook(page, viewport);
      const tour = page.getByTestId('tour-bar');
      const beacon = page.getByTestId('tour-beacon');
      for (let step = 2; step <= 4; step++) {
        await page.getByTestId('tour-next').click();
        await expect(tour).toHaveAttribute('data-quire-tour-step', String(step));
      }
      const rightLane = () =>
        page.evaluate(() =>
          document.documentElement.style.getPropertyValue('--q-tour-dock-right'),
        );

      const expectClearOf = async (dialogId: string) => {
        const dialog = page.getByTestId(dialogId);
        await expect(dialog).toBeVisible();
        await expect(tour).toHaveAttribute('data-docked', 'true');
        await expect(tour).toHaveAttribute('data-placement', placement);
        await expect(beacon).toBeVisible();
        await expect
          .poll(async () => {
            const report = await page.evaluate(() =>
              (
                window as unknown as {
                  __quireAgent: {
                    auditLayout: () => {
                      overlayOverlaps: unknown[];
                      occludedControls: unknown[];
                      clippedControls: unknown[];
                    };
                  };
                }
              ).__quireAgent.auditLayout(),
            );
            return {
              overlayOverlaps: report.overlayOverlaps,
              occludedControls: report.occludedControls,
              ...(placement === 'right' ? { clippedControls: report.clippedControls } : {}),
            };
          }, `${dialogId} unobstructed`)
          .toEqual({
            overlayOverlaps: [],
            occludedControls: [],
            ...(placement === 'right' ? { clippedControls: [] } : {}),
          });
        const close = dialog.getByRole('button', { name: 'Close' }).last();
        await expect
          .poll(async () => {
            const card = (await tour.boundingBox())!;
            const box = (await dialog.boundingBox())!;
            const ring = (await beacon.boundingBox())!;
            if (placement === 'banner') {
              // The banner sits above the sheet, and the ring has followed the sheet down under it.
              const cardBottom = card.y + card.height;
              return box.y >= cardBottom - 1 && ring.y >= cardBottom - 1;
            }
            // The card floats right of the dialog, and the ring surrounds its Close button.
            const target = (await close.boundingBox())!;
            return (
              card.x >= box.x + box.width &&
              card.x + card.width <= viewport.width &&
              ring.x <= target.x &&
              ring.y <= target.y &&
              ring.x + ring.width >= target.x + target.width &&
              ring.y + ring.height >= target.y + target.height
            );
          }, `${dialogId} clear of the tour card`)
          .toBe(true);
        await close.click();
        await expect(dialog).toBeHidden();
        await expect(tour).not.toHaveAttribute('data-docked', 'true');
        await expect.poll(rightLane).toBe('');
      };

      await page.getByTestId('ribbon-tab-typeset').click();
      await page.getByTestId('btn-more-typeset-options').click();
      await expectClearOf('typeset-craft-dialog');

      await page.getByTestId('ribbon-compile-book').click();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
        'data-quire-compile-state',
        'ready',
        { timeout: 40_000 },
      );

      await page.getByTestId('ribbon-tab-edit').click();
      await page.getByTestId('ribbon-open-images').click();
      await expectClearOf('images-dialog');

      await page.getByTestId('ribbon-tab-impose').click();
      await page.getByTestId('ribbon-impose-view').click();
      await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
      await page.getByTestId('ribbon-impose-options').click();
      await expectClearOf('impose-options-dialog');
    });
  }

  for (const { viewport, placement } of [
    { viewport: { width: 1366, height: 800 }, placement: 'right' as const },
    { viewport: { width: 1000, height: 680 }, placement: 'banner' as const },
  ]) {
    test(`Guided Tour immediately re-docks (${placement}) when a dialog opens during the celebration pause at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openTutorialBook(page, viewport);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      const tour = page.getByTestId('tour-bar');
      await expect(tour).toHaveAttribute('data-quire-tour-step', '1');

      // Complete Step 1 to enter the 1.1 s celebration pause, then immediately open Illustrations.
      await page.getByTestId('btn-next-spread').click();
      await page.getByTestId('ribbon-tab-edit').click();
      await page.getByTestId('ribbon-open-images').click();
      const dialog = page.getByTestId('images-dialog');
      await expect(dialog).toBeVisible();

      // Verify docking and zero overlap atomically WHILE `data-celebrating="true"` is still active.
      await expect
        .poll(
          () =>
            page.evaluate((expectedPlacement) => {
              const cardEl = document.querySelector<HTMLElement>('[data-testid="tour-bar"]');
              const dialogEl = document.querySelector<HTMLElement>('[data-testid="images-dialog"]');
              if (!cardEl || !dialogEl) return null;
              const card = cardEl.getBoundingClientRect();
              const box = dialogEl.getBoundingClientRect();
              const overlapX = Math.min(card.right, box.right) - Math.max(card.left, box.left);
              const overlapY = Math.min(card.bottom, box.bottom) - Math.max(card.top, box.top);
              const overlaps = overlapX > 1 && overlapY > 1;
              const clearPlacement =
                expectedPlacement === 'banner'
                  ? box.top >= card.bottom - 1
                  : card.left >= box.right - 1 && card.right <= window.innerWidth + 1;
              return {
                celebrating: cardEl.dataset.celebrating === 'true',
                docked: cardEl.dataset.docked === 'true',
                placement: cardEl.dataset.placement,
                overlaps,
                clearPlacement,
              };
            }, placement),
          `tour card docks (${placement}) during celebration pause`,
        )
        .toEqual({
          celebrating: true,
          docked: true,
          placement,
          overlaps: false,
          clearPlacement: true,
        });

      // After the pause advances to Step 2, the card stays docked clear of the open dialog.
      await expect(tour).toHaveAttribute('data-quire-tour-step', '2', { timeout: 5_000 });
      await expect(tour).toHaveAttribute('data-docked', 'true');
      await expect(tour).toHaveAttribute('data-placement', placement);

      await dialog.getByRole('button', { name: 'Close' }).last().click();
      await expect(dialog).toBeHidden();
      await expect(tour).not.toHaveAttribute('data-docked', 'true');
    });
  }

  test('arrow keys turn pages after ribbon clicks, sidebar chapters navigate on every view, Ctrl+K finds RTL, and edge tooltips stay onscreen', async ({
    page,
  }) => {
    await bootStudio(page);
    await page.getByTestId('input-import-epub').setInputFiles({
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
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.keyboard.press('ArrowRight');
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await page.keyboard.press('ArrowLeft');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');

    // Ctrl+K Command Palette searches "rtl" and jumps straight to Book Options -> Page direction with Top Layer Spotlight!
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('rtl');
    await page.getByTestId('palette-item-direction').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await expect(page.getByTestId('book-options-preview')).toBeVisible();
    await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
    const spotlightTopLayer = await page
      .getByTestId('spotlight-beacon')
      .evaluate((el) => el.matches('[popover]:popover-open'));
    expect(spotlightTopLayer).toBe(true);
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close' }).click();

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
    // Click Chapter 2 -> stays in Sheets and jumps to its sheet!
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await page.getByTestId('tree-node-2').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-last-toast',
      /Sheet \d+/,
    );
  });

  test('a book that fails to import leaves a copyable diagnostic report, even with no book open', async ({
    page,
  }) => {
    await bootStudio(page);
    await page.getByTestId('input-import-epub').setInputFiles({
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
    await page.getByTestId('input-import-epub').setInputFiles({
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
