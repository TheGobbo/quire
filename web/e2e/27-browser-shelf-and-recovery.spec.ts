import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import {
  failNextWorkerCallWithOom,
  importEpubFromWelcome,
  installWorkerOomInjector,
  openStudio,
  readDownloadBuffer,
  seedBrowserShelfEntries,
  waitForDraftSaved,
} from './helpers';

const FIRST_EPUB = buildSampleEpub({
  title: 'Bindery Shelf First Book',
  chapters: 2,
  paragraphsPerChapter: 4,
});

const OVERFLOW_EPUB = buildSampleEpub({
  title: 'Thirteenth Shelf Monograph',
  chapters: 2,
  paragraphsPerChapter: 4,
});

interface AuditReport {
  viewport: { width: number; height: number };
  theme: string;
  locale: string;
  clippedControls: unknown[];
  horizontalOverflows: Array<{ testId?: string; tag?: string }>;
  belowFoldControls: Array<{ containerScrollable?: boolean; testId?: string }>;
  overlappingControls: unknown[];
  overlayOverlaps: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  disabledParityIssues: unknown[];
  runtimeErrors: string[];
}

const auditLayout = (page: Page): Promise<AuditReport> =>
  page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );

async function expectCleanDialogAudit(
  page: Page,
  viewportWidth: number,
  locale: string,
) {
  const report = await auditLayout(page);
  const overflows = report.horizontalOverflows.filter((o) => {
    if (viewportWidth < 600 && (o.testId ?? '').startsWith('ribbon-panel-')) return false;
    // Matches the documented French 1024px File ribbon scroll exemption (21-manuscript-bridges.spec.ts).
    if (locale === 'fr' && viewportWidth <= 1024 && o.testId === 'ribbon-panel-file') return false;
    return true;
  });
  expect(report.clippedControls, 'clipped controls').toEqual([]);
  expect(overflows, 'horizontal overflows').toEqual([]);
  expect(
    report.belowFoldControls.filter((c) => !c.containerScrollable),
    'unreachable below-fold controls',
  ).toEqual([]);
  expect(report.overlappingControls, 'overlapping controls').toEqual([]);
  expect(report.overlayOverlaps, 'overlay overlaps').toEqual([]);
  expect(report.occludedControls, 'occluded controls').toEqual([]);
  expect(report.contrastIssues, 'contrast issues').toEqual([]);
  expect(report.disabledParityIssues, 'disabled parity issues').toEqual([]);
  expect(report.runtimeErrors, 'runtime errors').toEqual([]);
}

test.describe('Unified Browser Shelf, Multi-Tab Locks & Full-Storage Recovery', () => {
  test('opens Browser Storage from File ribbon, Command Palette, Welcome, and full-storage toast without closing the active book', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Browser Storage shelf recovery flow');

    await openStudio(page, { width: 1366, height: 768 });

    // 1. Import a book and grab a real .quire archive so seeded entries are genuine archives.
    await importEpubFromWelcome(page, 'first.epub', FIRST_EPUB, 'Bindery Shelf First Book');
    await waitForDraftSaved(page, 'Bindery Shelf First Book');

    // Open Browser Storage from File ribbon and verify entry size, usage, and direct .quire download.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-open-bookshelf').click();
    const dialog = page.getByTestId('bookshelf-dialog');
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('1 / 12');
    await expect(dialog).toContainText('This tab');
    const thisTabOpenBtn = dialog.locator('[data-testid^="bookshelf-open-"]').first();
    await expect(thisTabOpenBtn).toBeDisabled();
    await expect(thisTabOpenBtn).toHaveAttribute('data-q-tip', /this tab/i);
    const firstSize = page.locator('[data-testid^="bookshelf-size-"]').first();
    await expect(firstSize).toContainText(/\d+\s*(KB|MB)/);

    // Direct .quire download from the shelf row works without closing the active book.
    const downloadPromise = page.waitForEvent('download');
    await dialog.locator('[data-testid^="bookshelf-download-"]').first().click();
    const dl = await downloadPromise;
    expect(dl.suggestedFilename()).toMatch(/\.quire$/);
    const quireBuf = await readDownloadBuffer(dl);
    expect(quireBuf.byteLength).toBeGreaterThan(200);
    await expect(page.getByTestId('project-title')).toHaveText('Bindery Shelf First Book');

    // Close dialog, verify Ctrl+K Command Palette also opens Browser Storage cleanly.
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('bookshelf');
    await page.getByTestId('palette-item-bookshelf').click();
    await expect(dialog).toBeVisible();
    await dialog.getByRole('button', { name: 'Close' }).click();

    // 2. Delete the first entry, close the now-unsaved open book cleanly, and seed 12 entries.
    await page.getByTestId('ribbon-open-bookshelf').click();
    await dialog.locator('[data-testid^="bookshelf-delete-"]').first().click();
    await page.getByTestId('confirm-delete-bookshelf').click();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('0 / 12');
    await dialog.getByRole('button', { name: 'Close' }).click();

    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('replace-book-confirm')).toBeVisible();
    await page.getByTestId('confirm-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await seedBrowserShelfEntries(page, 12, Array.from(quireBuf));

    // Reload to Welcome -> verify Welcome shelf card displays 12/12 and Manage opens the dialog.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('welcome-shelf-usage')).toContainText('Shelf full · 12 of 12');
    await expect(page.getByTestId('welcome-shelf-full')).toBeVisible();
    await expect(page.getByTestId('welcome-import-file')).toHaveCount(0);
    await expect(page.getByTestId('welcome-shelf-view-all')).toContainText('+10');
    await expect(page.locator('[data-shelf-cell]')).toHaveCount(4);
    await page.getByTestId('welcome-shelf-manage').click();
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('12 / 12');
    await dialog.getByRole('button', { name: 'Close' }).click();

    // 3. Open a 13th book, make an edit -> storage-full toast appears with a Manage action button.
    await importEpubFromWelcome(page, 'overflow.epub', OVERFLOW_EPUB, 'Thirteenth Shelf Monograph');
    await page.getByTestId('ribbon-tab-typeset').click();
    const fontSizeInput = page.getByTestId('input-font-size');
    await fontSizeInput.fill('12');
    await fontSizeInput.press('Enter');

    const fullToastAction = page.getByTestId('toast-action-warn');
    await expect(fullToastAction).toBeVisible({ timeout: 15_000 });
    await fullToastAction.click();

    // BookshelfDialog opens directly WITHOUT closing the active 13th book!
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('project-title')).toHaveText('Thirteenth Shelf Monograph');
    await expect(page.getByTestId('bookshelf-usage')).toContainText('12 / 12');

    // Download an old entry directly, then delete it to free a slot.
    const oldDlPromise = page.waitForEvent('download');
    await page.getByTestId('bookshelf-download-doc-seed-01').click();
    const oldDl = await oldDlPromise;
    expect(oldDl.suggestedFilename()).toMatch(/\.quire$/);

    await page.getByTestId('bookshelf-delete-doc-seed-01').click();
    await expect(page.getByTestId('bookshelf-delete-confirm')).toBeVisible();
    await page.getByTestId('confirm-delete-bookshelf').click();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('11 / 12');

    // Save the active 13th book immediately into the newly freed slot.
    await page.getByTestId('bookshelf-save-btn').click();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('12 / 12');
    await expect(dialog).toContainText('Thirteenth Shelf Monograph');
    await expect(dialog).toContainText('This tab');
  });

  test('enforces per-document Web Locks across live tabs: Open a copy and disabled Delete on peer lock', async ({
    page,
    context,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Per-document Web Lock multi-tab check');

    const tab1 = page;
    await openStudio(tab1, { width: 1366, height: 768 });
    await importEpubFromWelcome(tab1, 'locked.epub', FIRST_EPUB, 'Bindery Shelf First Book');
    await waitForDraftSaved(tab1, 'Bindery Shelf First Book');

    // Tab 2 opens the same origin while Tab 1 keeps the book open and locked.
    const tab2 = await context.newPage();
    try {
      await openStudio(tab2, { width: 1366, height: 768 });
      await expect(tab2.getByTestId('welcome-shelf-card')).toContainText('Open in another tab');

      await tab2.getByTestId('welcome-shelf-manage').click();
      const dialog2 = tab2.getByTestId('bookshelf-dialog');
      await expect(dialog2).toBeVisible();
      await expect(dialog2).toContainText('Open in another tab');

      const openBtn = dialog2.locator('[data-testid^="bookshelf-open-"]').first();
      const deleteBtn = dialog2.locator('[data-testid^="bookshelf-delete-"]').first();
      await expect(openBtn).toHaveText('Open a copy');
      await expect(deleteBtn).toBeDisabled();
      await expect(deleteBtn).toHaveAttribute('data-q-tip', /another tab/i);

      // Opening a copy clones onto an independent docId while Tab 1 remains open and untouched.
      await openBtn.click();
      await expect(tab2.getByTestId('project-title')).toHaveText('Bindery Shelf First Book');
      await expect(tab1.getByTestId('project-title')).toHaveText('Bindery Shelf First Book');
      await waitForDraftSaved(tab2, 'Bindery Shelf First Book');

      // Closing Tab 1 releases its lock; refreshing in Tab 2 unlocks Delete on Tab 1's entry.
      await tab1.close();
      await tab2.getByTestId('ribbon-tab-file').click();
      await tab2.getByTestId('ribbon-open-bookshelf').click();
      await expect(dialog2).toBeVisible();
      await expect(dialog2.locator('[data-testid^="bookshelf-other-tab-"]')).toHaveCount(0);
      await expect(dialog2.locator('[data-testid^="bookshelf-delete-"]').first()).toBeEnabled();
    } finally {
      if (!tab2.isClosed()) await tab2.close();
    }
  });

  test('Discard & Close restores the last saved Browser Storage snapshot even after autosave runs', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Browser Storage discard rollback check');

    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'discard.epub', FIRST_EPUB, 'Bindery Shelf First Book');

    // Set font size to 11.5 and explicitly save to Browser Storage.
    await page.getByTestId('ribbon-tab-typeset').click();
    const fontSize = page.getByTestId('input-font-size');
    await fontSize.fill('11.5');
    await fontSize.press('Enter');
    await expect(fontSize).toHaveValue('11.5');

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-open-bookshelf').click();
    const dialog = page.getByTestId('bookshelf-dialog');
    await expect(dialog).toBeVisible();
    await page.getByTestId('bookshelf-save-btn').click();
    await expect(page.getByTestId('bookshelf-usage')).toContainText('1 / 12');
    await dialog.getByRole('button', { name: 'Close' }).click();

    // Edit font size to 14 and wait for the background autosave to write a newer timestamp.
    const savedAt = Math.floor(Date.now() / 1000);
    await page.getByTestId('ribbon-tab-typeset').click();
    await fontSize.fill('14');
    await fontSize.press('Enter');
    await waitForDraftSaved(page, 'Bindery Shelf First Book', savedAt + 1);

    // Close -> Discard & Close must preserve the saved book AND restore 11.5pt.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('replace-book-confirm')).toBeVisible();
    await page.getByTestId('confirm-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('welcome-shelf-card')).toContainText('Bindery Shelf First Book');

    await page.locator('[data-testid^="welcome-shelf-open-"]').first().click();
    await expect(page.getByTestId('project-title')).toHaveText('Bindery Shelf First Book');
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(page.getByTestId('input-font-size')).toHaveValue('11.5');
  });

  test('an out-of-memory crash offers its book once, links Settings, and Dismiss keeps the book on the shelf', async ({
    page,
    runtimeErrors,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Only the browser engine runs out of memory');
    runtimeErrors.allow(/out of memory/i);
    await installWorkerOomInjector(page);
    await openStudio(page, { width: 1366, height: 768 });

    // A genuine archive from the first book seeds 11 more entries: the shelf holds 12 of 12.
    await importEpubFromWelcome(page, 'first.epub', FIRST_EPUB, 'Bindery Shelf First Book');
    await waitForDraftSaved(page, 'Bindery Shelf First Book');
    await page.getByTestId('ribbon-tab-file').click();
    const download = page.waitForEvent('download');
    await page.getByTestId('ribbon-export-archive').click();
    const archive = await readDownloadBuffer(await download);
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await seedBrowserShelfEntries(page, 11, Array.from(archive));
    await page.reload();
    await expect(page.getByTestId('welcome-shelf-usage')).toContainText('12 of 12');

    // Open a shelf book, then let the engine run out of memory on its next call.
    const opener = page.locator('[data-testid^="welcome-shelf-open-"]').first();
    const bookId = (await opener.getAttribute('data-testid'))!.replace('welcome-shelf-open-', '');
    const title = ((await opener.textContent()) ?? '').trim();
    await opener.click();
    await expect(page.getByTestId('project-title')).toHaveText(title, { timeout: 30_000 });
    await page.getByTestId('ribbon-tab-file').click();
    await failNextWorkerCallWithOom(page, 'exportProjectArchive');
    await page.getByTestId('ribbon-export-archive').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible({ timeout: 30_000 });

    // One bar names the book; the grid leaves it out, and the hidden count skips it too.
    const bar = page.getByTestId('draft-recovery-banner');
    await expect(bar).toHaveCount(1);
    await expect(page.locator('#landing-recovery-title')).toHaveText(title);
    await expect(page.getByTestId(`welcome-shelf-open-${bookId}`)).toHaveCount(0);
    await expect(page.getByTestId('welcome-shelf-view-all')).toContainText('+9');
    const titles = await page
      .locator('[data-testid^="welcome-shelf-open-"], #landing-recovery-title')
      .evaluateAll((els) => els.map((el) => (el.textContent ?? '').trim()));
    expect(new Set(titles).size, `visible titles ${JSON.stringify(titles)}`).toBe(titles.length);

    // The memory hint links straight to Settings.
    const note = page.getByTestId('welcome-oom-note');
    await expect(note).toHaveCount(1);
    await expect(note.getByTestId('welcome-oom-settings')).toBeVisible();
    await note.getByTestId('welcome-oom-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('settings-dialog')).toHaveCount(0);

    // On a phone, Restore sits above the second action.
    await page.setViewportSize({ width: 390, height: 844 });
    const restoreBox = (await page.getByTestId('btn-restore-draft').boundingBox())!;
    const dismissBox = (await page.getByTestId('btn-discard-draft').boundingBox())!;
    expect(restoreBox.y + restoreBox.height).toBeLessThanOrEqual(dismissBox.y);
    await page.setViewportSize({ width: 1366, height: 768 });

    // The browser book is already on the shelf, so the second action only hides the bar.
    const dismiss = page.getByTestId('btn-discard-draft');
    await expect(dismiss).toHaveText('Dismiss');
    await expect(dismiss).toHaveAttribute('data-q-tip', /stays on the shelf/);
    await dismiss.click();
    await expect(bar).toHaveCount(0);
    await expect(page.getByTestId('welcome-shelf-view-all')).toContainText('+10');
    await expect(page.getByTestId('welcome-shelf-usage')).toContainText('12 of 12');

    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
    await expect(bar).toHaveCount(0);
    await expect(page.getByTestId('welcome-shelf-usage')).toContainText('12 of 12');
    await expect(page.getByTestId('welcome-shelf-view-all')).toContainText('+10');
  });

  const MATRIX_CASES = [
    { locale: 'en', theme: 'light', width: 1366, height: 768 },
    { locale: 'en', theme: 'dark', width: 1366, height: 768 },
    { locale: 'de', theme: 'light', width: 1024, height: 768 },
    { locale: 'fr', theme: 'dark', width: 1024, height: 768 },
    { locale: 'pt-BR', theme: 'light', width: 390, height: 844 },
    { locale: 'es', theme: 'dark', width: 390, height: 844 },
    { locale: 'de', theme: 'dark', width: 390, height: 844 },
  ] as const;

  for (const c of MATRIX_CASES) {
    test(`BookshelfDialog passes auditLayout across ${c.locale} ${c.theme} ${c.width}x${c.height}`, async ({
      page,
    }, testInfo) => {
      await page.addInitScript(
        ({ locale, theme }) => {
          window.localStorage.setItem('quire.locale', locale);
          window.localStorage.setItem('quire.theme', theme);
        },
        { locale: c.locale, theme: c.theme },
      );
      await page.setViewportSize({ width: c.width, height: c.height });
      await page.goto('/studio');
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await importEpubFromWelcome(page, 'audit.epub', FIRST_EPUB, 'Bindery Shelf First Book');
      await waitForDraftSaved(page, 'Bindery Shelf First Book');

      await page.getByTestId('ribbon-tab-file').click();
      await page.getByTestId('ribbon-open-bookshelf').click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeVisible();
      if (testInfo.project.name === 'local-native') {
        await page.getByTestId('bookshelf-save-btn').click();
        await expect(page.locator('[data-testid^="bookshelf-entry-"]').first()).toBeVisible();
      }

      await expectCleanDialogAudit(page, c.width, c.locale);
    });
  }
});
