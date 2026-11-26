import { readFile } from 'node:fs/promises';
import { expect, type Locator, type Page, test } from '@playwright/test';
import { buildSampleEpub } from './fixtures';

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

async function bootStudio(page: Page) {
  await page.goto('/');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

test.describe('Tutorial Mode, fitted spreads & human-friendly guidance', () => {
  test('tutorial book loads from the welcome screen and the guided tour drives real actions', async ({
    page,
  }) => {
    await bootStudio(page);
    const studio = page.locator('[data-quire-studio]');

    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('Pip the Bindery Mouse');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '1');

    // Step 1: leaf the fitted spread (page 1 alone on the right, then 2–3).
    const toolbar = page.getByTestId('preview-toolbar');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');
    await page.getByTestId('tour-action-turn-page').click();
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '3');

    // Step 2: the typo fix and smart quotes run through the real editing engine.
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2');
    await page.getByTestId('tour-action-fix-typo').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    await expect(firstBlock).not.toHaveValue(/\bteh\b/);
    await expect(firstBlock).toHaveValue(/\bthe dust\b/);
    await page.getByTestId('tour-action-smart-quotes').click();
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Smart typography updated/);

    // Step 3: compile from the tour.
    await page.getByTestId('tour-next').click();
    await page.getByTestId('tour-action-compile').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(page.getByTestId('spread-stage').locator('canvas').first()).toBeVisible();

    // Step 4: the health report opens on the deliberately low-resolution illustration.
    await page.getByTestId('tour-next').click();
    await page.getByTestId('tour-action-inspector').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();

    // Step 5: the illustrations gallery shows Pip's drawings.
    await page.getByTestId('tour-next').click();
    await page.getByTestId('tour-action-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    await expect(page.getByTestId('images-dialog').locator('img')).toHaveCount(2);
    await page.getByTestId('images-dialog').getByRole('button', { name: 'Close' }).click();

    // Step 6: impose duplex A4 sheets, then finish the tour.
    await page.getByTestId('tour-next').click();
    await page.getByTestId('tour-action-impose').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('tour-next')).toHaveText('Finish Tour');
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toBeHidden();
    await expect(studio).toHaveAttribute('data-quire-tour-step', '');
  });

  test('chapter preview and compiled volume leaf as fitted facing-page spreads', async ({ page }) => {
    await bootStudio(page);
    await page.getByTestId('input-import-epub').setInputFiles({
      name: 'bindery-chronicles.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    const toolbar = page.getByTestId('preview-toolbar');
    const stage = page.getByTestId('svg-preview-stage');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // Never a scrolling wall: at most one spread (two pages) is rendered, fitted inside the stage.
    await expect(stage.locator('[data-testid^="preview-svg-page-"]')).toHaveCount(1);
    await expectInside(page.getByTestId('preview-svg-page-1'), stage);
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');
    await expect(page.getByTestId('spread-indicator')).toHaveText(/^Page 1 of \d+$/);

    await page.getByTestId('btn-next-spread').click();
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await expect(stage.locator('[data-testid^="preview-svg-page-"]')).toHaveCount(2);
    await expect(page.getByTestId('spread-indicator')).toHaveText(/^Pages 2–3 of \d+$/);
    await expectInside(page.getByTestId('preview-svg-page-3'), stage);

    // Keyboard leafing (physical left = previous in a left-bound book).
    await page.keyboard.press('ArrowLeft');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');
    await page.keyboard.press('ArrowRight');
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');

    // Zoom in past fit, then back to Fit.
    const readout = page.getByTestId('zoom-readout');
    const fitted = await readout.textContent();
    await page.getByTestId('btn-zoom-in').click();
    await expect(readout).not.toHaveText(fitted ?? '');
    await page.getByTestId('btn-zoom-fit').click();
    await expect(readout).toHaveText(fitted ?? '');

    // Compiled volume uses the same spread model.
    await page.getByTestId('ribbon-compile-book').click();
    const compiledToolbar = page.getByTestId('spread-toolbar');
    await expect(compiledToolbar).toHaveAttribute('data-quire-spread-right-page', '1', {
      timeout: 40_000,
    });
    await page.keyboard.press('ArrowRight');
    await expect(compiledToolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await expect(compiledToolbar).toHaveAttribute('data-quire-spread-right-page', '3');
    await expectInside(page.getByTestId('spread-page-3'), page.getByTestId('spread-stage'));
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
    await expect(guidance).toContainText('too thick to bind as one book');

    // Compiling anyway surfaces bindery language, never raw MCP tool names.
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('toast-warn')).toContainText('Split it into physical volumes');
    await expect(studio).toHaveAttribute('data-quire-last-error', /set_physical_splits/);
    await expect(page.locator('body')).not.toContainText('set_physical_splits');

    // The notice's "Details" opens Settings → Diagnostics, which keeps the raw engine text.
    await page.getByTestId('toast-action-warn').click();
    await expect(page.getByTestId('settings-diagnostics')).toBeVisible();
    await expect(page.getByTestId('settings-problem-log')).toContainText('set_physical_splits');
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // One click opens the split dialog with a suggested target, applying it clears the guidance.
    await page.getByTestId('oversize-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeVisible();
    const target = Number(await page.getByTestId('auto-split-target-pages').inputValue());
    expect(target).toBeGreaterThan(260);
    await page.getByTestId('confirm-auto-split').click();
    await expect(guidance).toBeHidden({ timeout: 60_000 });
    await page.getByTestId('left-tab-physical').click();
    await expect(page.getByTestId('volume-card-2')).toBeVisible();
  });
});
