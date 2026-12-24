import { readFileSync } from 'node:fs';
import { type Download, expect, type Locator, type Page } from '@playwright/test';
import { extractZipEntries } from './fixtures';

/** Opens a section tab in a `QOptionsDialog` section rail and waits for it to be selected. */
export async function openOptionsSection(page: Page, sectionId: string, dialogTestId = 'typeset-craft-dialog') {
  const tab = page.getByTestId(dialogTestId).getByTestId(`options-section-${sectionId}`);
  await expect(tab).toBeVisible();
  if ((await tab.getAttribute('aria-selected')) !== 'true') {
    await tab.click();
  }
  await expect(tab).toHaveAttribute('aria-selected', 'true');
}

/**
 * Waits for every running animation that ends, such as a sheet or dialog sliding in, so a box is
 * measured, or a control scrolled to, where it comes to rest. Endless ones, such as a pulsing
 * ring, never finish and are left out.
 */
export async function settleAnimations(page: Page) {
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((animation) => animation.effect?.getComputedTiming().endTime !== Infinity)
        .map((animation) => animation.finished.catch(() => undefined)),
    ),
  );
}

// Ribbon labels refit one frame after the window changes size.
export const settleRibbon = (page: Page) => page.evaluate(() => new Promise<void>((resolve) =>
  requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
));

/** A Ribbon tab, as its `ribbon-tab-*` test id names it. */
export type RibbonTab = 'file' | 'manuscript' | 'design' | 'print';

/**
 * Presses the Ribbon tab `tab` and waits until it is selected. Manuscript, Design and Print each
 * open their own view of the book; File leaves the view alone. On a phone, pressing the tab that
 * is already selected opens or closes its sheet, as it does for a person.
 */
export async function openTab(page: Page, tab: RibbonTab) {
  const button = page.getByTestId(`ribbon-tab-${tab}`);
  await button.click();
  await expect(button).toHaveAttribute('aria-selected', 'true');
}

export async function openStudio(
  page: Page,
  viewport: { width: number; height: number } = { width: 1280, height: 800 },
) {
  await page.setViewportSize(viewport);
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  return page.locator('[data-quire-studio]');
}

/** A card in the Export dialog, named by its `export-format-*` test id. */
export type ExportChoice = 'quire' | 'reading_pdf' | 'epub' | 'docx' | 'markdown' | 'typst_bundle';

/**
 * Opens File > Export and picks `choice`. Returns the dialog's export button, unclicked, so a
 * caller can click it inside `Promise.all([page.waitForEvent('download'), button.click()])`.
 */
export async function chooseExport(page: Page, choice: ExportChoice): Promise<Locator> {
  await openTab(page, 'file');
  await page.getByTestId('ribbon-export').click();
  const card = page.getByTestId('export-manuscript-dialog').getByTestId(`export-format-${choice}`);
  await card.click();
  await expect(card).toHaveAttribute('aria-checked', 'true');
  return page.getByTestId('export-manuscript-submit');
}

/**
 * Opens Impose & Sewing Options from the Print ribbon on `sectionId` and returns the dialog. The
 * mark switches and the calibration sheet live there, not on the ribbon.
 */
export async function openImposeOptions(page: Page, sectionId: string): Promise<Locator> {
  await openTab(page, 'print');
  await page.getByTestId('ribbon-impose-options').click();
  const dialog = page.getByTestId('impose-options-dialog');
  await expect(dialog).toBeVisible();
  await openOptionsSection(page, sectionId, 'impose-options-dialog');
  return dialog;
}

/**
 * Opens the Signatures dialog from the Print ribbon, or the phone's Print sheet, on `section`
 * when one is named, and returns the dialog. The gathering fields, the page range, blank
 * placement and the flyleaves live there, beside the folding and the map of every signature.
 */
export async function openSignatures(page: Page, section?: 'gatherings' | 'blanks'): Promise<Locator> {
  const button = page.getByTestId('ribbon-signatures-map');
  if (!(await button.isVisible())) await openTab(page, 'print');
  await button.click();
  const dialog = page.getByTestId('signatures-dialog');
  await expect(dialog).toBeVisible();
  if (section) await openOptionsSection(page, section, 'signatures-dialog');
  return dialog;
}

/**
 * Shows `view` in the open Signatures dialog's preview by pressing its tab, as a user does.
 * Gatherings opens on its folding; the map lists each signature with its sheet and PDF.
 */
export async function showSignaturesView(page: Page, view: 'folding' | 'map'): Promise<void> {
  const tab = page.getByTestId('signatures-dialog').getByTestId(`signatures-view-${view}`);
  if ((await tab.getAttribute('aria-checked')) !== 'true') await tab.click();
  await expect(tab).toHaveAttribute('aria-checked', 'true');
}

/**
 * Opens Page & Paper from the Design ribbon, or the phone's Design sheet, on `section` when one
 * is named, and returns the dialog. The page size and the margins live there, not on the ribbon.
 */
export async function openPagePaper(page: Page, section?: 'paper' | 'margins'): Promise<Locator> {
  const button = page.getByTestId('ribbon-page-paper');
  if (!(await button.isVisible())) await openTab(page, 'design');
  await button.click();
  const dialog = page.getByTestId('page-paper-dialog');
  await expect(dialog).toBeVisible();
  if (section) await openOptionsSection(page, section, 'page-paper-dialog');
  return dialog;
}

/**
 * A control on the ribbon tab `tab`, on screen: a phone keeps the ribbon in a sheet that the
 * selected tab toggles, so the tab is pressed only while the control is out of sight.
 */
export async function ribbonControl(page: Page, tab: RibbonTab, testId: string): Promise<Locator> {
  const control = page.getByTestId(testId);
  if (!(await control.isVisible())) await openTab(page, tab);
  await expect(control).toBeVisible();
  return control;
}

/** Downloads the calibration sheet from Impose Options > Printer & duplex and closes the dialog. */
export async function downloadCalibrationSheet(page: Page): Promise<Download> {
  const dialog = await openImposeOptions(page, 'duplex');
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    dialog.getByTestId('impose-options-calibration').click(),
  ]);
  await page.getByTestId('impose-options-close').click();
  await expect(dialog).toBeHidden();
  return download;
}

/**
 * Marks the printer checked the way an agent would: Impose Options > Printer & duplex > My
 * printer prints true. A new book warns until its printer is checked, so a test that expects a
 * clean book, or a signature PDF download with no check, starts here. A book already checked is
 * left alone. Returns once the Status Bar counts the change, with the Ribbon on the tab it showed
 * before and no phone sheet open.
 */
export async function markPrinterChecked(page: Page) {
  const warnings = page.getByTestId('status-warnings');
  const statusWarnings = async () => ((await warnings.count()) ? await warnings.first().textContent() : null);
  const before = await statusWarnings();
  const selectedTab = page.locator('[data-testid^="ribbon-tab-"][aria-selected="true"]');
  const previous = (await selectedTab.count()) ? await selectedTab.first().getAttribute('data-testid') : null;
  const dialog = await openImposeOptions(page, 'duplex');
  await expect(dialog.getByTestId('impose-options-calibration')).toBeVisible();
  const printsTrue = dialog.getByTestId('impose-options-printer-true');
  const unchecked = (await printsTrue.count()) > 0;
  if (unchecked) {
    type Agent = { act(input: { steps: unknown[] }): Promise<{ ok: boolean; error?: { message?: string } }> };
    const result = await page.evaluate(() =>
      (window as unknown as { __quireAgent: Agent }).__quireAgent.act({
        steps: [{ ref: 'My printer prints true', action: 'press' }],
      }),
    );
    expect(result.error?.message ?? null).toBeNull();
    expect(result.ok).toBe(true);
    await expect(printsTrue).toHaveCount(0);
  }
  await page.getByTestId('impose-options-close').click();
  await expect(dialog).toBeHidden();
  await expectBackLayerReleased(page);
  // The check is saved when the dialog closes; the Status Bar counted the warning until then.
  if (unchecked && before !== null) await expect.poll(statusWarnings).not.toBe(before);
  // Clicking the selected tab on a phone opens its sheet, so only a different tab is clicked.
  if (previous && previous !== 'ribbon-tab-print') await page.getByTestId(previous).click();
  const sheet = page.getByTestId('phone-ribbon-sheet');
  if (await sheet.isVisible()) {
    await selectedTab.first().click();
    await expect(sheet).toBeHidden();
    await expectBackLayerReleased(page);
  }
}

/**
 * Opens the asset library through the Command Palette. The welcome screen's Library button and
 * File > Library reach it too; the palette is the route every screen shares.
 */
export async function openAssetsFromPalette(page: Page) {
  await expect(page.locator('[data-quire-studio]')).toBeVisible();
  await page.keyboard.press('Control+k');
  await expect(page.getByTestId('command-palette')).toBeVisible();
  await page.getByTestId('command-palette-input').fill('assets');
  await page.getByTestId('palette-item-assets').click();
}

/**
 * Removes ornaments a test uploaded to the library, which a Local Native worker shares with the
 * specs it runs next. Closes whatever dialogs are open to reach it.
 */
export async function cleanupUploadedOrnaments(
  page: Page,
  ids: readonly string[],
  width: number,
): Promise<void> {
  if (ids.length === 0 || page.isClosed()) return;
  const assetsDialog = page.getByTestId('assets-dialog');
  if (!(await assetsDialog.isVisible().catch(() => false))) {
    for (let i = 0; i < 4; i++) {
      const openModal = page.locator('[role="dialog"], [role="alertdialog"]').first();
      if (!(await openModal.isVisible().catch(() => false))) break;
      await page.keyboard.press('Escape');
      await openModal.waitFor({ state: 'hidden', timeout: 3_000 }).catch(() => {});
    }
    await openTab(page, 'file');
    if (width < 600) {
      await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    }
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(assetsDialog).toBeVisible();
  }
  for (const id of ids) {
    const removeBtn = assetsDialog.getByTestId(`remove-ornament-${id}`);
    if (!(await removeBtn.isVisible().catch(() => false))) continue;
    await removeBtn.click();
    const confirmBtn = page.getByTestId('confirm-remove-inuse-asset');
    const needsConfirm = await Promise.race([
      confirmBtn
        .waitFor({ state: 'visible', timeout: 5_000 })
        .then(() => true)
        .catch(() => false),
      removeBtn
        .waitFor({ state: 'hidden', timeout: 5_000 })
        .then(() => false)
        .catch(() => false),
    ]);
    if (needsConfirm && (await confirmBtn.isVisible().catch(() => false))) {
      await confirmBtn.click();
      await expect(page.getByTestId('assets-remove-inuse-confirm')).toBeHidden({ timeout: 10_000 });
    }
    await expect(removeBtn).toBeHidden({ timeout: 10_000 });
  }
  await assetsDialog.locator('[data-q-dialog-dismiss]').click();
  await expect(assetsDialog).toBeHidden();
}

/**
 * The tutorial's step count, `TUTORIAL_STEP_COUNT` in the app: the specs read it from here, never
 * from app code. The finish card reports one past it as its step.
 */
export const TUTORIAL_STEP_COUNT = 8;

/**
 * Starts the sample tutorial from the empty shell. A first visit offers Start; once the shelf
 * holds books the head offers Tutorial instead, which asks first when it would replace an
 * earlier tutorial book.
 */
export async function startTutorialFromWelcome(page: Page) {
  const tutorialRecorded = await page.evaluate(() => {
    const raw = window.localStorage.getItem('quire.tutorial');
    return Boolean(raw && (JSON.parse(raw) as { bookId?: string }).bookId);
  });
  await page
    .getByTestId('welcome-tutorial-book')
    .or(page.getByTestId('welcome-tutorial-replay'))
    .click();
  if (tutorialRecorded) await page.getByTestId('confirm-open-tutorial').click();
  // Local Native shows the book before the tutorial starts, and the `spreads` starter then resets the
  // view, so a caller acts only once the tutorial runs.
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1', {
    timeout: 40_000,
  });
  await beginFirstLesson(page);
}

export async function beginFirstLesson(page: Page) {
  const opening = page.getByTestId('tutorial-orientation');
  for (const stage of ['intro', 'map']) {
    await expect(opening).toHaveAttribute('data-stage', stage);
    await page.getByTestId('tutorial-next').click();
  }
  await expect(opening).toHaveCount(0);
}

/** Every surface the tutorial guide can show on: the rail or phone dock, the pinned card, the strip, the ring. */
export const TUTORIAL_GUIDE_SURFACES =
  '[data-testid="tutorial-dock"], [data-testid="tutorial-pin"], [data-testid="tutorial-strip"], [data-testid="tutorial-ring"]';

/** Ends the open tutorial with its close button and waits until no guide surface is left. */
export async function closeTutorialGuide(page: Page) {
  await page.getByTestId('tutorial-close').click();
  await expect(page.locator(TUTORIAL_GUIDE_SURFACES)).toHaveCount(0);
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '');
}

/**
 * Waits until the tutorial ring frames the shown control `testId` and holds nothing: no text and
 * no child elements. While the guide shows an instruction, it names the control by its own
 * visible label.
 */
export async function expectRingOn(page: Page, testId: string) {
  await expect
    .poll(
      () =>
        page.evaluate((id) => {
          const ring = document.querySelector('[data-testid="tutorial-ring"]');
          if (!ring) return 'no ring';
          if (ring.childElementCount !== 0 || ring.textContent !== '') return 'ring has content';
          const r = ring.getBoundingClientRect();
          // The ring stays inside the window, so it frames the part of the control on screen.
          const shown = Array.from(document.querySelectorAll(`[data-testid="${id}"], [data-tutorial-target="${id}"]`))
            .map((el) => el.getBoundingClientRect())
            .filter((b) => b.width > 0 && b.height > 0)
            .map((b) => ({
              left: Math.max(b.left, 0),
              top: Math.max(b.top, 0),
              right: Math.min(b.right, window.innerWidth),
              bottom: Math.min(b.bottom, window.innerHeight),
            }));
          if (shown.length === 0) return `${id} not shown`;
          // Framed: the ring covers the control, give or take the stroke it keeps inside the
          // window, and is not much larger than it.
          const area = (w: number, h: number) => Math.max(0, w) * Math.max(0, h);
          const framed = shown.some((b) => {
            const target = area(b.right - b.left, b.bottom - b.top);
            const covered = area(
              Math.min(r.right, b.right) - Math.max(r.left, b.left),
              Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top),
            );
            return covered >= target * 0.95 && area(r.width, r.height) <= target * 2.5;
          });
          if (!framed) return `ring at ${Math.round(r.left)},${Math.round(r.top)} misses ${id}`;
          // The instruction on screen names the ringed control by the label it shows.
          const flat = (text: string) => text.replace(/\u00ad/g, '').replace(/\s+/g, ' ').trim().toLowerCase();
          const instruction = Array.from(document.querySelectorAll<HTMLElement>('[data-testid="tutorial-locate"]'))
            .find((el) => el.getBoundingClientRect().width > 0);
          const control = Array.from(document.querySelectorAll<HTMLElement>(`[data-testid="${id}"], [data-tutorial-target="${id}"]`))
            .find((el) => el.getBoundingClientRect().width > 0);
          const label = control && !control.matches('input, textarea')
            ? (control.innerText.split('\n').map((line) => line.trim()).find(Boolean) ?? '') : '';
          if (instruction && label && !flat(instruction.innerText).includes(flat(label))) {
            return `instruction "${flat(instruction.innerText)}" does not name "${label}"`;
          }
          return 'framed';
        }, testId),
      { message: `ring on ${testId}` },
    )
    .toBe('framed');
}

/**
 * Whether every chapter tree in the left pane has mounted the rows for the pane's current scroll
 * position: in each tree, the mounted rows leave no gap in the part of the tree the pane shows.
 * The tree mounts rows in a render after a scroll, so until this holds the mounted rows can
 * still describe the old position. Runs in the page.
 */
function treesCoverPane(pane: HTMLElement): boolean {
  const view = pane.getBoundingClientRect();
  for (const tree of Array.from(pane.querySelectorAll('[role="tree"]'))) {
    const body = tree.firstElementChild as HTMLElement | null;
    if (!body) continue;
    const box = body.getBoundingClientRect();
    const top = Math.max(box.top, view.top);
    const bottom = Math.min(box.bottom, view.bottom);
    if (bottom <= top) continue;
    const slots = Array.from(tree.querySelectorAll('[data-q-tree-row]'));
    let reached = top;
    const rows = slots.map((slot) => slot.getBoundingClientRect()).sort((a, b) => a.top - b.top);
    for (const row of rows) {
      if (row.bottom <= reached) continue;
      // Top-level rows sit a few pixels apart; anything wider is a row that is not mounted.
      if (row.top > reached + 4) return false;
      reached = row.bottom;
      if (reached >= bottom) break;
    }
    if (reached < bottom - 0.5) return false;
  }
  return true;
}

/** Waits until the chapter trees have mounted the rows the left pane shows now. */
export async function expectTreesCaughtUp(page: Page) {
  await expect
    .poll(() => page.getByTestId('left-pane-scroll').evaluate(treesCoverPane), {
      message: 'chapter tree rows mounted for the left pane scroll position',
      intervals: [20],
    })
    .toBe(true);
}

/**
 * Scrolls the left pane the way a person would until a row of `tree` with `hasText` is in view,
 * then returns it. The chapter tree mounts only the rows near the viewport, so a row far down a
 * long book is not in the page until the pane scrolls to it, and a row mounted just past the
 * edge of the view goes again when the pane scrolls away. Each step looks only once the trees
 * have mounted the rows for the current scroll position, pages down by less than the pane so no
 * row is skipped, and the row counts as found only inside the pane, where it stays mounted
 * until something scrolls.
 */
export async function revealTreeRow(tree: Locator, hasText: string | RegExp): Promise<Locator> {
  const row = tree.locator('[role="treeitem"]', { hasText }).first();
  const pane = tree.page().getByTestId('left-pane-scroll');
  const match =
    typeof hasText === 'string'
      ? { text: hasText, source: null, flags: '' }
      : { text: '', source: hasText.source, flags: hasText.flags };
  // Start at the top of this tree, then page down through it.
  await tree.evaluate((el) => el.scrollIntoView({ block: 'start' }));
  await expect
    .poll(
      async () => {
        if (!(await pane.evaluate(treesCoverPane))) return false;
        return tree.evaluate((el, { text, source, flags }) => {
          const view = el.closest('[data-testid="left-pane-scroll"]');
          if (!view) throw new Error('the tree is not in the left pane');
          // Same text rule as `hasText`: whitespace collapsed, a string ignores case.
          const matches = (raw: string) => {
            const s = raw.replace(/\s+/g, ' ').trim();
            return source === null
              ? s.toLowerCase().includes(text.toLowerCase())
              : new RegExp(source, flags).test(s);
          };
          const found = Array.from(el.querySelectorAll('[role="treeitem"]')).find((r) =>
            matches(r.textContent ?? ''),
          );
          const box = view.getBoundingClientRect();
          if (found) {
            const at = found.getBoundingClientRect();
            if (at.top >= box.top - 0.5 && at.bottom <= box.bottom + 0.5) return true;
            found.scrollIntoView({ block: 'nearest' });
          } else {
            view.scrollTop += view.clientHeight * 0.8;
          }
          return false;
        }, match);
      },
      { message: `tree row ${String(hasText)} in view`, intervals: [20], timeout: 30_000 },
    )
    .toBe(true);
  return row;
}

/** A Section Menu action, as the `section-menu-{action}-{nodeId}` item names it. */
export type SectionAction = 'edit' | 'merge' | 'startBook' | 'group' | 'include' | 'exclude' | 'divider' | 'ungroup';

/** The node id a navigator row stands for, read from its `tree-node-{id}` test id. */
export async function rowNodeId(row: Locator): Promise<number> {
  const testId = await row.getAttribute('data-testid');
  const id = /^tree-node-(\d+)/.exec(testId ?? '')?.[1];
  if (!id) throw new Error(`not a chapter row: ${testId}`);
  return Number(id);
}

/**
 * Opens the Section Menu of the navigator row for `nodeId` and picks `action`. The row need not
 * be selected: every row carries its own menu.
 */
export async function chooseSectionAction(page: Page, nodeId: number, action: SectionAction) {
  await page.getByTestId(`section-menu-${nodeId}`).click();
  await page.getByTestId(`section-menu-${action}-${nodeId}`).click();
}

export async function importEpubFromWelcome(
  page: Page,
  name: string,
  buffer: Buffer,
  expectedTitle?: string,
) {
  await page.getByTestId('input-import-file').setInputFiles({
    name,
    mimeType: 'application/epub+zip',
    buffer,
  });
  if (expectedTitle) {
    await expect(page.getByTestId('project-title')).toHaveText(expectedTitle, { timeout: 30_000 });
    // The busy card appears only after a delay. A hidden card alone can mean the import just started.
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '', { timeout: 30_000 });
    await expect(page.getByTestId('busy-overlay')).toBeHidden({ timeout: 30_000 });
  }
}

export async function importPdfFromWelcome(
  page: Page,
  name: string,
  buffer: Buffer,
  expectedTitle?: string,
) {
  await page.getByTestId('input-import-file').setInputFiles({
    name,
    mimeType: 'application/pdf',
    buffer,
  });
  if (expectedTitle) {
    await expect(page.getByTestId('project-title')).toHaveText(expectedTitle, { timeout: 30_000 });
    await expect(page.getByTestId('busy-overlay')).toBeHidden({ timeout: 30_000 });
  }
}

/**
 * Asserts the outer Studio shell has zero scroll drift and that the Top Bar stays pinned
 * at y = 0 while the Status Bar stays pinned flush with the bottom of the viewport.
 */
export async function expectShellPinned(page: Page) {
  const metrics = await page.evaluate(() => {
    const shell = document.querySelector('[data-quire-studio]') as HTMLElement | null;
    const topBar = document.querySelector('[data-testid="top-bar"]')?.getBoundingClientRect();
    const statusBar = document.querySelector('[data-testid="status-bar"]')?.getBoundingClientRect();
    return {
      docScrollTop: document.documentElement.scrollTop,
      bodyScrollTop: document.body.scrollTop,
      shellScrollTop: shell?.scrollTop ?? -1,
      topBarY: topBar?.y ?? -1,
      statusBottom: statusBar?.bottom ?? -1,
      innerHeight: window.innerHeight,
    };
  });
  expect(metrics.docScrollTop).toBe(0);
  expect(metrics.bodyScrollTop).toBe(0);
  expect(metrics.shellScrollTop).toBe(0);
  expect(metrics.topBarY).toBeGreaterThanOrEqual(0);
  expect(metrics.topBarY).toBeLessThanOrEqual(1);
  expect(Math.abs(metrics.statusBottom - metrics.innerHeight)).toBeLessThanOrEqual(2);
}

export async function readDownloadBuffer(download: Download): Promise<Buffer> {
  const filePath = await download.path();
  expect(filePath).toBeTruthy();
  return readFileSync(filePath!);
}

export function expectValidPdfBuffer(buf: Buffer, minBytes = 200) {
  expect(buf.subarray(0, 5).toString('ascii')).toBe('%PDF-');
  expect(buf.length).toBeGreaterThan(minBytes);
}

export function expectValidSignaturesZip(buf: Buffer, expectedCount: number) {
  const entries = extractZipEntries(buf);
  expect(entries).toHaveLength(expectedCount);
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    expect(entry.name).toMatch(/\.pdf$/i);
    expectValidPdfBuffer(entry.data, 200);
  }
  return entries;
}

/** Waits until `locator` has stopped moving: two polls in a row read the same box. */
export async function expectStill(locator: Locator) {
  let lastBox = '';
  await expect
    .poll(async () => {
      const box = JSON.stringify(await locator.boundingBox());
      const still = box === lastBox;
      lastBox = box;
      return still;
    })
    .toBe(true);
}

/**
 * Lists every choice of a segmented control that loses part of its label, falls below a 24px
 * tap target, or is cut by a scroller or the window edge, which would also cut its inset focus
 * ring. An empty list means each choice is whole and reachable.
 */
export function segmentedChoiceFaults(choices: Locator) {
  return choices.evaluateAll((nodes) => nodes.flatMap((choice) => {
    const box = choice.getBoundingClientRect();
    const text = choice.querySelector('[data-q-slot="segmented-label"]')!;
    const problems: string[] = [];
    if (text.scrollWidth - text.clientWidth > 1) problems.push('label cut');
    if (box.height < 24 || box.width < 24) problems.push('small target');
    for (let el = choice.parentElement; el; el = el.parentElement) {
      const style = getComputedStyle(el);
      if (style.overflowX === 'visible' && style.overflowY === 'visible') continue;
      const clip = el.getBoundingClientRect();
      if (box.left < clip.left - 0.5 || box.right > clip.right + 0.5) problems.push('clipped');
    }
    if (box.left < 0 || box.right > innerWidth) problems.push('offscreen');
    return problems.length ? [`${choice.textContent}: ${problems.join(', ')}`] : [];
  }));
}

/** All draft metadata snapshots kept in IndexedDB (both runtimes keep them in the browser). */
export async function readDraftMetas(page: Page): Promise<Array<{ title: string; savedAtUnix: number }>> {
  return page.evaluate(async () => {
    const DB_NAME = 'quire-browser-drafts';
    // Opening a database that does not exist yet would create it at version 1 and block the
    // app's own upgrade, so look before opening.
    const known = await indexedDB.databases();
    if (!known.some((db) => db.name === DB_NAME)) return [];
    return new Promise<Array<{ title: string; savedAtUnix: number }>>((resolve) => {
      const open = indexedDB.open(DB_NAME);
      open.onerror = () => resolve([]);
      open.onsuccess = () => {
        const db = open.result;
        const done = (metas: Array<{ title: string; savedAtUnix: number }>) => {
          db.close();
          resolve(metas);
        };
        if (!db.objectStoreNames.contains('draft_meta')) return done([]);
        const getAll = db.transaction('draft_meta', 'readonly').objectStore('draft_meta').getAll();
        getAll.onerror = () => done([]);
        getAll.onsuccess = () => {
          const rows = Array.isArray(getAll.result)
            ? (getAll.result as Array<{ title?: unknown; savedAtUnix?: unknown }>)
            : [];
          done(
            rows
              .filter(
                (r): r is { title: string; savedAtUnix: number } =>
                  typeof r?.title === 'string' && typeof r?.savedAtUnix === 'number',
              )
              .map((r) => ({ title: r.title, savedAtUnix: r.savedAtUnix })),
          );
        };
      };
    });
  });
}

/**
 * Waits until the debounced draft snapshot of the book titled `title` is stored, so a reload
 * that follows finds a draft to recover. `sinceUnix` rejects a snapshot older than that second.
 */
export async function waitForDraftSaved(page: Page, title: string, sinceUnix = 0) {
  await expect
    .poll(
      async () => {
        const metas = await readDraftMetas(page);
        return metas.some((meta) => meta.title === title && meta.savedAtUnix >= sinceUnix);
      },
      { timeout: 30_000 },
    )
    .toBe(true);
}

/**
 * Runs `edit`, then waits for the draft snapshot that the edit schedules. The store writes it
 * about 1.4 s after the engine confirms the edit, behind any work the edit queued, so the
 * caller can then assert that the edit started nothing else (no compile, no impose).
 */
export async function settleEdit(page: Page, title: string, edit: () => Promise<void>) {
  const startedUnix = await page.evaluate(() => Math.floor(Date.now() / 1000));
  await edit();
  // The snapshot lands more than one second after the edit, so an older one never matches.
  await waitForDraftSaved(page, title, startedUnix + 1);
}

/** Seeds `count` valid archive entries directly into IndexedDB to test capacity limits deterministically. */
export async function seedBrowserShelfEntries(page: Page, count: number, sampleQuireBytes: number[]) {
  await page.evaluate(
    async ({ count, sampleBytes }) => {
      const bytes = new Uint8Array(sampleBytes);
      const db = await new Promise<IDBDatabase>((resolve, reject) => {
        const req = indexedDB.open('quire-browser-drafts', 3);
        req.onupgradeneeded = () => {
          const target = req.result;
          for (const storeName of ['drafts', 'draft_meta', 'draft_snapshots']) {
            if (!target.objectStoreNames.contains(storeName)) {
              target.createObjectStore(storeName, { keyPath: 'id' });
            }
          }
        };
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      });
      const baseUnix = Math.floor(Date.now() / 1000) - 3600;
      const tx = db.transaction(['drafts', 'draft_meta'], 'readwrite');
      const drafts = tx.objectStore('drafts');
      const metas = tx.objectStore('draft_meta');
      for (let i = 1; i <= count; i += 1) {
        const id = `doc-seed-${String(i).padStart(2, '0')}`;
        const title = `Archived Ledger ${i}`;
        const savedAtUnix = baseUnix + i * 10;
        drafts.put({ id, title, savedAtUnix, bytes, sourceKind: 'epub' });
        metas.put({ id, title, savedAtUnix, sizeBytes: bytes.byteLength, sourceKind: 'epub' });
      }
      await new Promise<void>((resolve, reject) => {
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error);
        tx.onabort = () => reject(tx.error);
      });
      db.close();
    },
    { count, sampleBytes: sampleQuireBytes },
  );
}

/**
 * Lets a test end the browser engine the way a real out-of-memory abort does. After
 * `failNextWorkerCallWithOom(page, method)`, the reply to the next worker call of `method`
 * reaches the client as the worker's own `wasm_oom` failure, so the client, the store, and
 * storage run their real crash path. Other calls in flight are left alone.
 */
export async function installWorkerOomInjector(page: Page) {
  await page.addInitScript(() => {
    const state = window as unknown as { __quireOomMethod?: string; __quireOomId?: unknown };
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      const msg = args[0] as { id?: unknown; method?: unknown } | null;
      if (state.__quireOomMethod && msg && msg.method === state.__quireOomMethod) {
        state.__quireOomMethod = undefined;
        state.__quireOomId = msg.id;
      }
      return post.apply(this, args as Parameters<Worker['postMessage']>);
    };
    const desc = Object.getOwnPropertyDescriptor(Worker.prototype, 'onmessage')!;
    Object.defineProperty(Worker.prototype, 'onmessage', {
      configurable: true,
      get() {
        return desc.get!.call(this);
      },
      set(handler: ((this: Worker, ev: MessageEvent) => unknown) | null) {
        const wrapped =
          typeof handler === 'function'
            ? function (this: Worker, ev: MessageEvent) {
                const data = ev.data as { id?: unknown } | null;
                if (state.__quireOomId !== undefined && data && typeof data === 'object' && data.id === state.__quireOomId) {
                  state.__quireOomId = undefined;
                  const oom = { id: data.id, ok: false, error: 'WASM out of memory (allocation aborted)', errorCode: 'wasm_oom' };
                  return handler.call(this, new MessageEvent('message', { data: oom }));
                }
                return handler.call(this, ev);
              }
            : handler;
        desc.set!.call(this, wrapped);
      },
    });
  });
}

export async function failNextWorkerCallWithOom(page: Page, method: string) {
  await page.evaluate((m) => {
    (window as unknown as { __quireOomMethod?: string }).__quireOomMethod = m;
  }, method);
}

/**
 * A completed step waits for the learner: every task mark of the step is done.
 */
export async function expectTutorialStepDone(page: Page, step: number) {
  const studio = page.locator('[data-quire-studio]');
  await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(step));
  const marks = page.locator('[data-testid="tutorial-pips"] [data-state]');
  await expect.poll(() => marks.evaluateAll((nodes) =>
    nodes.length > 0 && nodes.every((el) => el.getAttribute('data-state') === 'done'),
  ), { timeout: 30_000 }).toBe(true);
  await expectRingOn(page, 'tutorial-next');
  await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(step));
  await page.getByTestId('tutorial-next').click();
  await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(step + 1));
}

/**
 * Closes every notice on screen before a layout audit about something else. A notice over a dialog
 * sits in its footer row or over the lower edge of its body (e2e 16 and 18 state where), and the
 * audit would report what it covers. Locale-free: the dismiss button is each notice's last button.
 */
export async function dismissVisibleNotices(page: Page) {
  const notices = page.locator('[data-testid="toast-stack"] > [data-q-persistent-overlay]');
  const dismiss = page
    .locator('[data-testid="toast-stack"] > [data-q-persistent-overlay] > button:last-child:visible')
    .first();
  for (let i = 0; i < 6 && (await dismiss.isVisible()); i++) {
    await dismiss.click({ timeout: 2_000 }).catch(() => undefined);
  }
  await expect(notices).toHaveCount(0);
}

/**
 * Waits until a phone dialog's back-dismiss history entry has left `window.history.state`.
 * Leaving phone layout with a dialog open releases that entry through an async `history.go(-1)`,
 * and a reload issued while that traversal is in flight can be dropped after the unsaved-work
 * prompt; specs that reload after resizing out of phone layout wait here first.
 */
export async function expectBackLayerReleased(page: Page) {
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window.history.state as { __quireBackLayer?: number } | null)?.__quireBackLayer ?? null,
      ),
    )
    .toBeNull();
}

/**
 * Print Sheets PDF opens its check every time, before the file. Answers it with Download, the
 * user's last step; start waiting for the download before the click that asks for the file.
 */
export async function confirmPrintCheck(page: Page) {
  const check = page.getByTestId('export-preflight-dialog');
  await expect(check).toBeVisible({ timeout: 60_000 });
  await page.getByTestId('preflight-download-anyway').click();
  await expect(check).toHaveCount(0);
}

function activeSpreadPage(page: Page) {
  return page.evaluate(() => {
    const { __quireAgent } = window as unknown as { __quireAgent: { getCraftTelemetry(): { activeSpreadPage: number | null } } };
    return __quireAgent.getCraftTelemetry().activeSpreadPage;
  });
}

/**
 * Turns widow protection on by hand, as the `inspect` step would, for a test that skips it. The sample
 * opens with it off, and without it Tighten spacing cannot fix both short endings.
 */
export async function turnOnWidowGuard(page: Page) {
  const tab = page.getByTestId('ribbon-tab-design');
  const guard = page.getByTestId('switch-widow-control');
  if (!(await guard.isVisible())) await tab.click();
  await guard.click();
  await expect(guard).toBeChecked();
  if (await page.getByTestId('phone-ribbon-sheet').isVisible()) await tab.click();
}

/**
 * Compare both page breaks, turn widow protection on, then start the separate chapter endings
 * lesson. The sample opens with protection off, so the Inspector already lists isolated lines.
 */
export async function exerciseWidows(page: Page, expectedPages?: readonly [number, number]) {
  const id = (name: string) => page.getByTestId(name);
  const studio = page.locator('[data-quire-studio]');
  const follow = async (name: string) => {
    await expectRingOn(page, name);
    await id(name).click();
  };
  await expect(studio).toHaveAttribute('data-quire-tutorial-step', '5');
  await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
  await expect(studio).toHaveAttribute('data-quire-widows', /^[1-9]\d*$/, { timeout: 40_000 });
  const phone = await page.evaluate(() => window.matchMedia('(max-width: 640px) and (min-height: 501px)').matches);
  await follow('status-inspector-toggle');
  await follow('inspector-tab-widows');
  if (expectedPages) {
    // Other isolated lines can come before the facing pair; the pair sits next to each other.
    const rows = page.getByTestId(/^widow-page-/);
    await expect(rows.nth(expectedPages.length - 1)).toBeVisible();
    const texts = await rows.allTextContents();
    const first = texts.findIndex((text) => new RegExp(`\\b${expectedPages[0]}\\b`).test(text));
    expect(first, `isolated lines ${texts.join(' | ')}`).toBeGreaterThanOrEqual(0);
    for (const [i, expected] of expectedPages.entries()) {
      await expect(id(`widow-page-${first + i}`)).toContainText(String(expected));
    }
  }
  // The unedited sample has earlier isolated lines. The guided pair is the same on a direct jump.
  const example = page.getByTestId(/^widow-page-/).filter({ hasText: /\b26\b/ });
  await expect(example).toHaveCount(1);
  await follow((await example.getAttribute('data-testid'))!);
  await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
  const spreadPage = () => activeSpreadPage(page);
  const affected = await spreadPage();
  expect(affected).toBeGreaterThan(1);
  if (expectedPages) {
    for (const kind of ['widow', 'orphan']) {
      await expect(page.locator(`[data-break-wash="${kind}"]`)).toHaveCount(1);
    }
    await id('tutorial-show-lines').click();
    await expect.poll(spreadPage).toBe(affected);
  }
  if (phone) await follow('phone-return-back');
  await follow('tutorial-next');
  if (phone) {
    await follow('craft-inspector-close');
    await follow('ribbon-tab-design');
  } else if (!(await id('switch-widow-control').isVisible())) {
    await follow('ribbon-tab-design');
  }
  await follow('switch-widow-control');
  await follow('ribbon-compile-book');
  await expect(studio).toHaveAttribute('data-quire-widows', '0', { timeout: 40_000 });
  // The result names the pages and keeps the same spread in view.
  await expect.poll(spreadPage).toBe(affected);
  await expect(page.locator('[data-break-wash]')).toHaveCount(0);
  await expect(id('tutorial-result')).toBeVisible();
  await expect(id('tutorial-result')).toContainText(String(affected));
  await expectTutorialStepDone(page, 5);
  if (phone) await follow('status-inspector-toggle');
  await expectRingOn(page, 'inspector-tab-trailing');
}

/** The sample's preview names the chapters and spacing changes that should appear after applying. */
export async function applyPreviewedEndings(page: Page) {
  const apply = page.getByTestId('inspector-nudge-apply-previewed');
  await expectRingOn(page, 'inspector-nudge-apply-previewed');
  const preview = await page.getByTestId(/^trailing-row-/).evaluateAll((rows) => rows.map((row) => ({
    id: row.getAttribute('data-testid')!.replace('trailing-row-', 'override-row-'),
    deltas: row.textContent?.match(/−[\d.]+ (?:pt|em)/g) ?? [],
  })));
  expect(preview.length).toBeGreaterThan(0);
  for (const row of preview) expect(row.deltas.length, row.id).toBeGreaterThan(0);
  await apply.click();
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-short-trailing', '0', {
    timeout: 40_000,
  });
  await expect(page.getByTestId('inspector-tab-overrides')).toHaveAttribute('aria-expanded', 'true');
  const changes = page.locator('[data-testid^="override-row-"][data-tutorial-change]');
  await expect(changes).toHaveCount(preview.length);
  await expect(changes.first()).toBeInViewport({ ratio: 1 });
  for (const { id, deltas } of preview) {
    const row = page.getByTestId(id);
    await expect(row).toHaveAttribute('data-tutorial-change', '');
    for (const delta of deltas) await expect(row).toContainText(delta);
  }
  const result = page.getByTestId('tutorial-result');
  await expect(result).toContainText(`Short chapter endings · ${preview.length} → 0`);
  await expect(result).toContainText('Chapter VI');
  await expectRingOn(page, 'override-tune-6');
}

/** Playwright's actionability scroll can rescue a button hidden behind the ribbon. Check it in place. */
export async function expectOverrideInReach(page: Page) {
  await expectRingOn(page, 'tutorial-next');
  const inspector = page.getByTestId('craft-inspector');
  await expect(inspector).toHaveJSProperty('scrollTop', 0);
  for (const control of [
    inspector.locator('[data-testid^="override-editor-"] > strong'),
    inspector.getByTestId('override-leading-input'),
    inspector.getByTestId('override-tracking-input'),
    page.getByTestId('tutorial-next'),
  ]) {
    const hit = await control.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    });
    expect(hit, `${control} is clear of sticky headings and the ribbon`).toBe(true);
  }
}

/** From the short ending in Chapter II, inspect VI without applying a second edit. */
export async function inspectOtherChapter(page: Page, from: 'spread' | 'emptySheets' = 'spread') {
  // Only Spread reports a page. Capture the actual starting point before leaving it.
  const previous = await activeSpreadPage(page);
  if (previous === null) throw new Error('Expected the starting spread before inspecting Chapter VI');
  if (from === 'emptySheets') {
    await page.getByTestId('view-mode-imposed').click();
    await expect(page.getByTestId('imposed-empty-stage')).toBeVisible();
  }
  await expectRingOn(page, 'override-tune-6');
  const row = page.getByTestId('override-row-6');
  const values = (await row.innerText()).match(/−[\d.]+/g)!.map((v) => -Number(v.slice(1)));
  const tune = (await row.getByRole('button', { name: /Tune.*Chapter VI/ }).boundingBox())!;
  await page.mouse.click(tune.x + tune.width / 2, tune.y + tune.height / 2);
  await expect(page.getByTestId('override-editor-6')).toBeVisible();
  await expect.poll(() => activeSpreadPage(page)).toBeGreaterThan(previous);
  for (const [i, key] of ['leading', 'tracking'].entries()) {
    await expect.poll(async () => Number(await page.getByTestId(`override-${key}-input`).inputValue())).toBe(values[i]);
  }
  await expect(page.getByTestId('tutorial-result')).toContainText('only to this chapter');
  await expectOverrideInReach(page);
}
