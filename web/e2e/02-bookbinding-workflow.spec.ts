import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { buildSampleEpub } from './fixtures';

const SAMPLE_EPUB = buildSampleEpub();

test.describe('Craft Bookbinding Workflow (Dual Runtime)', () => {
  test('import, edit + undo/redo, smart typography, compile, image prep + invalidation, split, impose, archive, and persistence', async ({
    page,
  }, testInfo) => {
    await page.goto('/');
    const studio = page.locator('[data-quire-studio]');
    const expectedMode = testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm';
    await expect(studio).toHaveAttribute('data-quire-runtime', expectedMode);

    // 1. Import EPUB -> immediate SVG preview
    await page.getByTestId('input-import-epub').setInputFiles({
      name: 'bindery-chronicles.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // 2. Edit a chapter block, verify Undo/Redo
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const firstTextarea = page.locator('[data-testid^="block-editor-"]').first();
    const originalText = await firstTextarea.inputValue();
    expect(originalText).toContain('teh');
    const fixedText = originalText.replace('teh', 'the');
    await firstTextarea.fill(fixedText);
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(page.getByTestId('btn-undo')).toBeEnabled();
    await expect(firstTextarea).toHaveValue(fixedText);

    await page.getByTestId('btn-undo').click();
    await expect(firstTextarea).toHaveValue(originalText);
    await page.getByTestId('btn-redo').click();
    await expect(firstTextarea).toHaveValue(fixedText);

    // 3. Smart Typography dry-run exposes telemetry summary, then applies cleanly
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    await page.getByTestId('btn-smart-dry-run').click();
    await expect(studio).toHaveAttribute('data-quire-dry-run-summary', /smart_typography dry-run/);
    await page.getByTestId('btn-smart-apply').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeHidden();

    // 4. Compile Book -> PDF spreads + telemetry numbers + Craft Inspector traces
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    expect(Number(await studio.getAttribute('data-quire-pages'))).toBeGreaterThanOrEqual(4);
    expect(Number(await studio.getAttribute('data-quire-sheets'))).toBeGreaterThanOrEqual(1);
    expect(Number(await studio.getAttribute('data-quire-signatures'))).toBeGreaterThanOrEqual(1);

    const spreadCanvas = page.getByTestId('spread-stage').locator('canvas').first();
    await expect(spreadCanvas).toBeVisible();
    const box = await spreadCanvas.boundingBox();
    expect(box && box.width > 50 && box.height > 50).toBe(true);

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await page.getByTestId('status-inspector-toggle').click();

    // Settings → Diagnostics saves a plain-text report that includes the engine traces.
    await page.getByTestId('btn-settings').click();
    const reportDownload = page.waitForEvent('download');
    await page.getByTestId('settings-save-report').click();
    const report = await readFile((await (await reportDownload).path())!, 'utf8');
    expect(report).toContain('Quire diagnostic report');
    expect(report).toContain('Book: "The Bindery Chronicles"');
    expect(report).toContain('Engine traces:');
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // 5. Images Gallery renders real thumbnail and mutating image invalidates stale compileState
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    const imgEl = page.getByTestId('images-dialog').locator('img').first();
    await expect(imgEl).toBeVisible();
    await expect
      .poll(async () => imgEl.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(0);
    await page.getByTestId('images-dialog').getByRole('switch', { name: 'B&W Grayscale' }).click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'idle');
    await page.getByTestId('images-dialog').getByRole('button', { name: 'Close' }).click();

    // 6. Auto-Split Physical Volumes
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-auto-split').click();
    await page.getByTestId('auto-split-target-pages').fill('24');
    await page.getByTestId('confirm-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeHidden();

    // 7. Impose Sheets (front + back) & download Calibration Sheet PDF
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');
    await page.getByTestId('btn-next-sheet').click();
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');

    const calDownloadPromise = page.waitForEvent('download');
    await page.getByTestId('ribbon-calibration-btn').click();
    const calBytes = await readFile((await (await calDownloadPromise).path())!);
    expect(calBytes.subarray(0, 5).toString('ascii')).toBe('%PDF-');

    // 8. Export portable .quire archive
    await page.getByTestId('ribbon-tab-file').click();
    const archiveDownloadPromise = page.waitForEvent('download');
    await page.getByTestId('ribbon-export-archive').click();
    const archiveDownload = await archiveDownloadPromise;
    expect(archiveDownload.suggestedFilename()).toMatch(/\.quire$/);
    const archiveBytes = await readFile((await archiveDownload.path())!);
    expect(archiveBytes.byteLength).toBeGreaterThan(200);

    // 9. Runtime-specific persistence (Local Bookshelf w/ visible checkpoint tag vs IndexedDB draft)
    if (expectedMode === 'local_native') {
      await page.getByTestId('ribbon-open-bookshelf').click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeVisible();
      await page.getByTestId('bookshelf-label-input').fill('e2e-checkpoint');
      await page.getByTestId('bookshelf-save-btn').click();
      const firstEntry = page.locator('[data-testid^="bookshelf-entry-"]').first();
      await expect(firstEntry).toBeVisible();
      await expect(firstEntry).toContainText('e2e-checkpoint');
      await page.reload();
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await page.locator('[data-testid^="welcome-shelf-open-"]').first().click();
      await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    } else {
      await page.waitForTimeout(1800);
      await page.reload();
      await expect(page.getByTestId('draft-recovery-banner')).toBeVisible();
      await page.getByTestId('btn-restore-draft').click();
      await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    }
  });
});
