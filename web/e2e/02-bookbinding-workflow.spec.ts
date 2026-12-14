import { readFile } from 'node:fs/promises';
import type { Page } from '@playwright/test';
import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { openOptionsSection, openStudio, startTutorialFromWelcome, waitForDraftSaved } from './helpers';

const SAMPLE_EPUB = buildSampleEpub();

test.describe('Craft Bookbinding Workflow (Dual Runtime)', () => {
  test('import, edit + undo/redo, smart typography, compile, image prep + invalidation, split, impose, archive, and persistence', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    const studio = page.locator('[data-quire-studio]');
    const expectedMode = testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm';
    await expect(studio).toHaveAttribute('data-quire-runtime', expectedMode);

    // 1. Import EPUB -> immediate SVG preview
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'bindery-chronicles.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // 2. Edit a chapter block, verify Undo/Redo
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const firstProse = page.locator('[data-testid^="block-prose-"]').first();
    await firstProse.click();
    const firstTextarea = page.locator('[data-testid^="block-editor-"]').first();
    const originalText = await firstTextarea.inputValue();
    expect(originalText).toContain('teh');
    const fixedText = originalText.replace('teh', 'the');
    await firstTextarea.fill(fixedText);
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(page.getByTestId('btn-undo')).toBeEnabled();
    await expect(firstProse).toHaveText(fixedText);

    await page.getByTestId('btn-undo').click();
    await expect(firstProse).toHaveText(originalText);
    await page.getByTestId('btn-redo').click();
    await expect(firstProse).toHaveText(fixedText);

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
    await openOptionsSection(page, 'help', 'settings-dialog');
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
    await page.getByTestId('image-tab-image').click();
    await page.getByTestId('images-dialog').getByRole('switch', { name: 'B&W Grayscale' }).click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'idle');
    await page.getByTestId('images-dialog').getByRole('button', { name: 'Close' }).click();

    // 6. Split Physical Volumes in unified Split into Books editor
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    const splitDialog = page.getByTestId('split-books-dialog');
    await expect(splitDialog).toBeVisible();
    await splitDialog.locator('[data-testid^="split-here-"]').first().click();
    await expect(page.getByTestId('split-book-2')).toBeVisible();
    await page.getByTestId('confirm-split-books').click();
    await expect(splitDialog).toBeHidden();

    // 7. Impose Sheets (front + back), Bookbinder-JS parity (Quarto, Sewing, Manual Duplex, Per-Sig PDF), & Calibration Sheet
    await page.getByTestId('ribbon-tab-impose').click();
    // Regression check: Impose Options & Print Output buttons all fit cleanly at 1280×720 AND 1024×680
    const optBtnBox = await page.getByTestId('ribbon-impose-options').boundingBox();
    const calBtnBox = await page.getByTestId('ribbon-calibration-btn').boundingBox();
    expect(optBtnBox && calBtnBox && optBtnBox.x + optBtnBox.width <= calBtnBox.x + 1).toBe(true);
    await page.setViewportSize({ width: 1024, height: 680 });
    const opt1024 = await page.getByTestId('ribbon-impose-options').boundingBox();
    const dl1024 = await page.getByTestId('ribbon-impose-download').boundingBox();
    expect(opt1024 && dl1024 && opt1024.x + opt1024.width < dl1024.x && dl1024.x + dl1024.width <= 1024).toBe(true);
    await page.setViewportSize({ width: 1280, height: 720 });

    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');
    await page.getByTestId('btn-next-sheet').click();
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');

    // Regression check: Arrow navigation on Sheets stays active after opening & closing a ribbon Select
    await page.getByTestId('select-impose-format').click();
    // Escape must reach an open list, or it closes nothing and the list keeps the arrow keys.
    await expect(page.getByRole('listbox')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toBeHidden();
    await page.getByTestId('imposed-sheet-stage').focus();
    await page.keyboard.press('ArrowLeft');
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');

    // Switch to Quarto 4-up on the ribbon; the dialog's copy of the fold select follows.
    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();

    // Open Impose Options dialog: verify the Quarto schematic, enable Sewing Marks & Manual Duplex, and page_range validation
    await page.getByTestId('ribbon-impose-options').click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
    // Quarto backs print head-to-head: turned page numbers carry a baseline rule (6 vs 9).
    await page.getByTestId('impose-preview-sheet').click();
    await page.getByTestId('impose-preview-side').click();
    await expect
      .poll(() => page.getByTestId('impose-preview-turned-baseline').count())
      .toBeGreaterThan(0);
    // The page range commits on Enter; a refused range keeps its text with the reason.
    const pageRange = page.getByTestId('input-page-range');
    await pageRange.fill('8-4');
    await pageRange.press('Enter');
    await expect(page.getByTestId('page-range-error')).toBeVisible();
    await expect(pageRange).toHaveValue('8-4');
    await pageRange.fill('1-999');
    await pageRange.press('Enter');
    await expect(page.getByTestId('page-range-error')).toContainText('exceeds');
    await pageRange.fill('');
    await pageRange.press('Enter');
    await expect(page.getByTestId('page-range-error')).toHaveCount(0);

    await openOptionsSection(page, 'layout', 'impose-options-dialog');
    await expect(page.getByTestId('select-impose-format-dialog')).toContainText('Quarto');
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await page.getByTestId('select-sewing-mode').click();
    await page.getByRole('option', { name: /Signature centerfold/ }).click();
    await expect(page.getByTestId('input-sewing-stations')).toBeVisible();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await page.getByTestId('select-duplex-mode').click();
    await page.getByRole('option', { name: /Manual duplex/ }).click();
    await expect(page.getByTestId('switch-reverse-manual-backs')).toBeVisible();
    await page.getByTestId('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('impose-options-dialog')).toBeHidden();

    // Per-signature PDF download from the Signatures Map (opened from the ribbon)
    await page.getByTestId('ribbon-signatures-map').click();
    const sigMap = page.getByTestId('signatures-dialog');
    await expect(sigMap).toBeVisible();
    await expect(page.getByTestId('sig-dialog-legend')).toContainText('Quarto 4-up · 8 pp/sh');
    const sigDownloadPromise = page.waitForEvent('download');
    await page.getByTestId('sig-dialog-download-1').click();
    await expect(page.getByTestId('export-preflight-dialog')).toBeVisible();
    await page.getByTestId('preflight-download-anyway').click();
    const sigDownload = await sigDownloadPromise;
    expect(sigDownload.suggestedFilename()).toMatch(/-sig1-manual\.pdf$/);
    const sigBytes = await readFile((await sigDownload.path())!);
    expect(sigBytes.subarray(0, 5).toString('ascii')).toBe('%PDF-');
    await sigMap.getByRole('button', { name: 'Close' }).last().click();
    await expect(sigMap).toBeHidden();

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

    // 9. Unified Shelf persistence (Local Bookshelf w/ checkpoint tag vs Browser Storage)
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
      // Manage button on the welcome Bookshelf card opens the full Bookshelf dialog (delete & checkpoints).
      await page.getByTestId('welcome-shelf-manage').click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeVisible();
      await expect(page.locator('[data-testid^="bookshelf-delete-"]').first()).toBeVisible();
      await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeHidden();
      await page.locator('[data-testid^="welcome-shelf-open-"]').first().click();
      await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    } else {
      await waitForDraftSaved(page, 'The Bindery Chronicles');
      await page.reload();
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await expect(page.getByTestId('welcome-shelf-card')).toBeVisible();
      await page.getByTestId('welcome-shelf-manage').click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeVisible();
      await expect(page.locator('[data-testid^="bookshelf-entry-"]').first()).toContainText(
        'The Bindery Chronicles',
      );
      await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeHidden();
      await page.locator('[data-testid^="welcome-shelf-open-"]').first().click();
      await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');
    }
  });
});

/**
 * Shown notices that overlap an action: the Edit Review footer buttons (found from its Apply
 * button, so the check does not lean on how the footer opts into the notice lift) and the
 * tutorial rail's Back and Next.
 */
function noticeOverlaps(page: Page, applyTestId: string) {
  return page.evaluate((apply) => {
    const shown = (el: Element) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    };
    const footer = document.querySelector(`[data-testid="${apply}"]`)?.parentElement;
    const actions = [
      ...(footer ? footer.querySelectorAll('button') : []),
      ...document.querySelectorAll('[data-testid="tutorial-prev"], [data-testid="tutorial-next"]'),
    ].filter(shown);
    const notices = [...document.querySelectorAll('[data-testid="toast-stack"] > *')].filter(shown);
    const hits: string[] = [];
    for (const n of notices.map((el) => el.getBoundingClientRect())) {
      for (const a of actions) {
        const r = a.getBoundingClientRect();
        if (n.left < r.right && r.left < n.right && n.top < r.bottom && r.top < n.bottom) {
          hits.push(a.getAttribute('data-testid') ?? a.textContent?.trim() ?? '');
        }
      }
    }
    return { noticeShown: notices.length > 0, footerActions: footer ? footer.querySelectorAll('button').length : 0, hits };
  }, applyTestId);
}

test.describe('Notices beside docked panels', () => {
  test('notices track the canvas toolbar as panels open, close and resize', async ({ page }) => {
    await openStudio(page, { width: 1024, height: 768 });
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'long-title.epub',
      mimeType: 'application/epub+zip',
      buffer: buildSampleEpub({ title: 'Bindery'.repeat(12) }),
    });
    const stack = page.getByTestId('toast-stack');
    const checkPlacement = async () => {
      // Focus pauses dismissal while the canvas resizes around the same notification.
      await stack.getByRole('status').first().focus();
      await expect.poll(() => stack.evaluate((el) => {
        const canvas = document.querySelector('[data-testid="canvas-area"]')?.getBoundingClientRect();
        const bar = document.querySelector('[data-testid="preview-toolbar"]')?.getBoundingClientRect();
        if (!canvas || !bar) return null;
        const box = el.getBoundingClientRect();
        return {
          centred: Math.abs(box.left + box.width / 2 - bar.left - bar.width / 2) <= 1,
          clearsBar: box.bottom < bar.top,
          inside: box.left >= canvas.left && box.right <= canvas.right && el.scrollWidth <= el.clientWidth,
        };
      })).toEqual({ centred: true, clearsBar: true, inside: true });
    };
    await checkPlacement();
    await page.getByTestId('toggle-left-pane').click();
    await checkPlacement();
    await page.getByTestId('toggle-left-pane').click();
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await checkPlacement();
    await page.setViewportSize({ width: 920, height: 720 });
    await checkPlacement();
    await page.getByTestId('status-inspector-toggle').click();
    await page.setViewportSize({ width: 390, height: 844 });
    await checkPlacement();
  });

  for (const viewport of [
    { width: 1024, height: 768 },
    { width: 1366, height: 768 },
  ]) {
    test(`a notice never covers the Edit Review footer or the tutorial rail at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openStudio(page, viewport);
      await startTutorialFromWelcome(page);
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
      await expect(page.getByTestId('tutorial-next')).toBeVisible();
      await page.getByTestId('view-mode-edit').click();

      // Find & Replace opens its review panel from the Quick Find bar.
      for (const { open, panel, apply } of [
        { open: ['ribbon-smart-typography'], panel: 'smart-typography-dialog', apply: 'btn-smart-apply' },
        { open: ['ribbon-find-replace', 'btn-quick-find-review'], panel: 'find-replace-dialog', apply: 'btn-replace-apply' },
      ]) {
        await page.getByTestId('ribbon-tab-edit').click();
        for (const id of open) await page.getByTestId(id).click();
        await expect(page.getByTestId(panel)).toBeVisible();
        // Copy Report raises a notice; it outlives Settings and lands beside the open panel.
        await page.getByTestId('btn-settings').click();
        await openOptionsSection(page, 'help', 'settings-dialog');
        await page.getByTestId('settings-copy-report').click();
        await expect(page.locator('[data-testid="toast-stack"] > [data-testid^="toast-"]').last()).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('settings-dialog')).toBeHidden();
        await expect(page.getByTestId(panel)).toBeVisible();
        await expect
          .poll(() => noticeOverlaps(page, apply), { message: `${panel}: notice clear of the footer and the rail` })
          .toEqual({ noticeShown: true, footerActions: 2, hits: [] });
        await page.getByTestId(apply).locator('xpath=..').getByRole('button', { name: 'Close' }).click();
        await expect(page.getByTestId(panel)).toBeHidden();
      }
    });
  }
});
