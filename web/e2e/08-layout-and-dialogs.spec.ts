import { expect, test } from './test';
import { buildSamplePdf, loadGrandChronicleEpub } from './fixtures';
import { expectShellPinned, importEpubFromWelcome, openStudio, readDownloadBuffer } from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();
const SMALL_PDF = buildSamplePdf({
  pages: 16,
  widthMm: 148,
  heightMm: 210,
  title: 'Replacement Monograph',
});

test.describe('Pass 1 — Layout Invariants, Dialog Geometry & Unsaved-Work Guards', () => {
  test('hover path stays continuous on short and long blocks, and multi-panel jumps keep ribbon & status bar pinned', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Select Chapter 1 (which opens with a short 1-line dialogue block + longer prose blocks + plate).
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const ch1Node = page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 1:/ }).first();
    await ch1Node.click();
    await expect(page.getByTestId('text-edit-view')).toContainText(/Chapter 1:/);

    // 1. Hover path invariant across BOTH a normal block and a short 1-line block:
    // moving laterally toward Delete NEVER drops :hover, and .msTools stays vertically inside .msBlock.
    const blocks = page.locator('[data-testid^="block-card-"]');
    const sampleIndices = [0, 1, 2];
    for (const idx of sampleIndices) {
      const block = blocks.nth(idx);
      const delBtn = block.locator('[data-testid^="delete-block-"]');
      const blockBox = await block.boundingBox();
      const delBox = await delBtn.boundingBox();
      expect(blockBox && delBox).toBeTruthy();

      // Tool buttons must sit strictly inside the block bounds vertically & horizontally
      expect(delBox!.y).toBeGreaterThanOrEqual(blockBox!.y - 1);
      expect(delBox!.y + delBox!.height).toBeLessThanOrEqual(blockBox!.y + blockBox!.height + 1);
      expect(delBox!.x + delBox!.width).toBeLessThanOrEqual(blockBox!.x + blockBox!.width + 1);

      const startX = blockBox!.x + blockBox!.width * 0.4;
      const endX = delBox!.x + delBox!.width / 2;
      const midY = delBox!.y + delBox!.height / 2;
      for (let step = 0; step <= 8; step++) {
        await page.mouse.move(startX + ((endX - startX) * step) / 8, midY);
        const pointerEvents = await delBtn.evaluate(
          (el) => window.getComputedStyle(el.parentElement!).pointerEvents,
        );
        expect(pointerEvents).toBe('auto');
      }
    }

    // 2. Multi-panel stress test on novel-scale book: LeftPane + Craft Inspector + Smart Typography
    // jumping across distant chapters must NEVER push the ribbon off-screen or create a void below Inspector.
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smartPanel = page.getByTestId('smart-typography-dialog');
    await expect(smartPanel).toBeVisible();

    const diffCards = smartPanel.locator('[data-testid^="diff-card-"]');
    await expect(diffCards.first()).toBeVisible({ timeout: 20_000 });
    const cardCount = await diffCards.count();
    await diffCards.nth(Math.min(cardCount - 1, 8)).click();
    await page.waitForTimeout(300);
    await expectShellPinned(page);

    // 3. Leaving Edit auto-closes Smart Typography right panel cleanly
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(smartPanel).toHaveCount(0);
    await page.getByTestId('status-inspector-toggle').click();
    await expect(studio).toHaveAttribute('data-quire-runtime', /browser_wasm|local_native/);
  });

  test('workspace dialogs lock geometry, align slider thumbs, promote to full-screen on compact viewports, and decouple Typeset from Impose', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Illustrations Studio: locked size across placements, centered slider thumb, zoom pill visible
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    await expect(page.getByTestId('image-preview-zoom-pill')).toBeVisible();

    const inlineBox = await imgDialog.boundingBox();
    const sliderAlign = await page.getByTestId('image-slider-width').evaluate((thumb) => {
      const t = thumb.getBoundingClientRect();
      const track = thumb.parentElement!.getBoundingClientRect();
      return Math.abs(t.top + t.height / 2 - (track.top + track.height / 2));
    });
    expect(sliderAlign).toBeLessThanOrEqual(2);

    await imgDialog.getByRole('radio', { name: 'Plate' }).click();
    const plateBox = await imgDialog.boundingBox();
    await imgDialog.getByRole('radio', { name: 'Hidden' }).click();
    const hiddenBox = await imgDialog.boundingBox();
    expect(Math.abs(inlineBox!.height - plateBox!.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(inlineBox!.height - hiddenBox!.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(inlineBox!.width - plateBox!.width)).toBeLessThanOrEqual(1);

    // Compact viewport (< 820px): horizontal filmstrip MUST NOT crush preview/controls to zero height
    await page.setViewportSize({ width: 760, height: 700 });
    const zoomPillBox = await page.getByTestId('image-preview-zoom-pill').boundingBox();
    expect(zoomPillBox && zoomPillBox.height > 16).toBe(true);
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await page.setViewportSize({ width: 1280, height: 800 });

    // 2. Book Options: Reset Defaults, Fonts & Ornaments shortcut, and compact viewport full-screen sheet
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptDialog = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptDialog).toBeVisible();
    await expect(page.getByTestId('book-options-reset')).toBeVisible();
    await page.getByTestId('book-options-open-assets').click();
    await expect(bookOptDialog).toBeHidden();
    await expect(page.getByTestId('assets-dialog')).toBeVisible();
    await page.getByTestId('assets-dialog').getByRole('button', { name: 'Close' }).click();

    // Compact monitor (1000x650) -> full-screen responsive sheet
    await page.setViewportSize({ width: 1000, height: 650 });
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(bookOptDialog).toBeVisible();
    const compactBox = await bookOptDialog.boundingBox();
    expect(compactBox!.x).toBe(0);
    expect(compactBox!.y).toBe(0);
    expect(compactBox!.width).toBe(1000);
    expect(compactBox!.height).toBe(650);
    await bookOptDialog.getByRole('button', { name: 'Close' }).click();
    await page.setViewportSize({ width: 1280, height: 800 });

    // 3. Returning from Impose to Typeset leaves the Sheets view & edits stay in fast preview (no surprise full recompile)
    // Auto-split first so Vol 1 is quick (~100 pp) for fast compile/impose toggle verification
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-auto-split').click();
    await page.getByTestId('auto-split-target-pages').fill('80');
    await page.getByTestId('confirm-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeHidden();
    // The dialog closes before the split runs; the split ends by resetting compiled output, so
    // wait for it to finish before compiling.
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Auto-split into/, {
      timeout: 30_000,
    });
    await expect(studio).toHaveAttribute('data-quire-busy', '');

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 60_000 });
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });

    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);

    await page.getByTestId('switch-justify').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'idle');
    await page.waitForTimeout(350);
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'idle');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);
  });

  test('unsaved-work red paths: beforeunload arms on edits, Cancel preserves book, Save .quire First exports archive, Replace proceeds', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Make an uncommitted text draft -> persists across view switches & arms beforeunload!
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const firstEditor = page.locator('[data-testid^="block-editor-"]').first();
    const origDraftVal = await firstEditor.inputValue();
    await firstEditor.fill(`${origDraftVal} [unsaved draft note]`);
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('svg-preview-stage')).toBeVisible({ timeout: 20_000 });
    await page.getByTestId('view-mode-edit').click();
    await expect(page.locator('[data-testid^="block-editor-"]').first()).toHaveValue(
      `${origDraftVal} [unsaved draft note]`,
    );

    const armed = await page.evaluate(() => {
      const ev = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(ev);
      return ev.defaultPrevented;
    });
    expect(armed).toBe(true);

    // Attempt to import another book over the active project via File ribbon
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-input-pdf').setInputFiles({
      name: 'replacement.pdf',
      mimeType: 'application/pdf',
      buffer: SMALL_PDF,
    });
    const confirmDialog = page.getByTestId('replace-book-confirm');
    await expect(confirmDialog).toBeVisible();

    // Red path A: Cancel keeps current project untouched
    await confirmDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirmDialog).toBeHidden();
    await expect(page.getByTestId('project-title')).toHaveText('The Grand Bindery Chronicle');

    // Red path B: Re-trigger replace -> "Save .quire First" downloads valid archive, then confirm replaces cleanly
    await page.getByTestId('ribbon-input-pdf').setInputFiles({
      name: 'replacement.pdf',
      mimeType: 'application/pdf',
      buffer: SMALL_PDF,
    });
    await expect(confirmDialog).toBeVisible();
    const [quireDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('save-before-replace-book').click(),
    ]);
    expect(quireDl.suggestedFilename()).toMatch(/\.quire$/);
    const quireBuf = await readDownloadBuffer(quireDl);
    expect(quireBuf.subarray(0, 2).toString('ascii')).toBe('PK');

    await page.getByTestId('confirm-replace-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('Replacement Monograph', {
      timeout: 30_000,
    });
  });
});
