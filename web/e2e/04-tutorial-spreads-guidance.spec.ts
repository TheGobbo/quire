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
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

test.describe('Tutorial Mode, fitted spreads, command palette & UX polish', () => {
  test('9-step Gingerbread Man tutorial stays crisp above dialogs, Back restores beacon, Smart Typography jumps to block, Signature Map & blanks work', async ({
    page,
  }) => {
    await bootStudio(page);
    const studio = page.locator('[data-quire-studio]');

    // Welcome screen opens The Little Gingerbread Man on Step 1.
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '1');
    await expect(page.getByTestId('tour-beacon')).toBeVisible();

    // Step 1: click real Next Spread -> turns spread & auto-advances to Step 2.
    const toolbar = page.getByTestId('preview-toolbar');
    await expect(toolbar).toHaveAttribute('data-quire-spread-right-page', '1');
    await page.getByTestId('btn-next-spread').click();
    await expect(toolbar).toHaveAttribute('data-quire-spread-left-page', '2');
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2', {
      timeout: 5_000,
    });

    // Step 2: Text view -> image blocks are non-editable cards (P0 guard!), delete REMOVE ME & save -> side-by-side Smart Typography (last card unblocked!) -> apply -> Step 3.
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const imgCard = page.locator('[data-testid^="image-block-card-"]').first();
    await expect(imgCard).toBeVisible();
    await expect(imgCard.locator('textarea')).toHaveCount(0);

    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    await expect(firstBlock).toHaveValue(/REMOVE ME/);
    const original = await firstBlock.inputValue();
    await firstBlock.fill(original.replace('REMOVE ME ', ''));
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(firstBlock).not.toHaveValue(/REMOVE ME/);

    await page.getByTestId('ribbon-smart-typography').click();
    const smartPanel = page.getByTestId('smart-typography-dialog');
    await expect(smartPanel).toBeVisible();
    // Auto-diff appears immediately with Now/New rows; clicking the LAST diff card is unblocked by the tour!
    await expect(smartPanel).toContainText(/\d+ changes/);
    await expect(smartPanel).toContainText(/Chapter/i);
    await smartPanel.locator('[data-testid^="diff-card-"]').last().click();
    // Switching scope between all chapters and current chapter refreshes live diff.
    await page.getByTestId('smart-scope-current').click();
    await expect(smartPanel).toContainText(/\d+ changes/);
    await page.getByTestId('smart-scope-current').click();
    await page.getByTestId('btn-smart-apply').click();
    await expect(smartPanel).toBeHidden();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '3', {
      timeout: 5_000,
    });

    // Clicking Back returns to Step 2, keeps the beacon ring lit, and MUST NOT bounce back to Step 3!
    await page.getByTestId('tour-prev').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2');
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await page.waitForTimeout(1000);
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '2');
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '3');

    // Step 3: Structure -> open Rename dialog and verify tour stays in Top Layer above the dialog backdrop!
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-rename-node').click();
    await expect(page.getByTestId('rename-node-dialog')).toBeVisible();
    const tourInTopLayer = await page
      .getByTestId('tour-bar')
      .evaluate((el) => Boolean(el.closest('[popover]:popover-open')));
    expect(tourInTopLayer).toBe(true);
    await page.getByTestId('rename-node-dialog').getByRole('button', { name: 'Cancel' }).click();

    await page.getByTestId('tour-action-rename').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '4', {
      timeout: 5_000,
    });

    // Step 4: Typeset -> Book Options (tour docks cleanly above xl dialog; Headers clickable; real TOC chapters; independent Binding vs Text flow) -> Compile Book -> Step 5.
    await page.getByTestId('tour-action-book-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await page.getByTestId('switch-headers').click();
    await page.getByTestId('switch-toc-enabled').click();
    await expect(page.getByTestId('book-options-preview')).toContainText(/Chapter I/i);
    await page.getByTestId('switch-toc-enabled').click();
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close' }).click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '5', {
      timeout: 5_000,
    });

    // Step 5: Craft Inspector opens via "Show Health Report" -> auto-advances to Step 6.
    await page.getByTestId('tour-action-inspector').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '6', {
      timeout: 5_000,
    });

    // Step 6: Spacious Illustrations Studio preview -> close -> auto-advances to Step 7.
    await page.getByTestId('tour-action-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    await expect(page.getByTestId('image-page-preview')).toBeVisible();
    await page.getByTestId('images-dialog').getByRole('radio', { name: 'Plate' }).click();
    await expect(page.getByTestId('image-page-preview')).toHaveAttribute(
      'data-placement',
      'full_page_plate',
    );
    await page.getByTestId('images-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '7', {
      timeout: 5_000,
    });

    // Step 7: Impose Sheets -> Visual Signature Map (Text / Blank / Flyleaf), blank placement & flyleaves work live!
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('signature-plan-strip')).toBeVisible();
    await expect(page.getByTestId('signature-plan-strip')).toContainText(/Flyleaf/i);
    await expect(page.getByTestId('imposed-warnings-banner')).toHaveCount(0);

    // Add 1 front flyleaf and verify the Signature Map reflects 2 flyleaf pages live.
    const frontFly = page.getByTestId('input-front-flyleaves');
    await frontFly.fill('1');
    await frontFly.press('Enter');
    await expect(page.getByTestId('signature-plan-strip')).toContainText(/Flyleaf \(2\)/i, {
      timeout: 20_000,
    });

    // Non-printing fold guide is hidden until hover.
    const sheetFrame = page.getByTestId('imposed-side-1');
    const guideOpacityIdle = await sheetFrame.locator('span').first().evaluate((el) =>
      Number.parseFloat(window.getComputedStyle(el).opacity),
    );
    expect(guideOpacityIdle).toBe(0);

    // Toggling an imposition mark auto-reimposes in place without resetting to an empty prompt.
    await page.getByTestId('switch-fold-marks').click();
    await expect(page.getByTestId('imposed-empty-stage')).toHaveCount(0);
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 20_000 });

    // Clicking Download Sheets PDF with active craft warnings opens the Preflight dialog.
    await page.getByTestId('ribbon-impose-download').click();
    await expect(page.getByTestId('export-preflight-dialog')).toBeVisible();
    await page.getByTestId('preflight-inspect').click();
    await expect(page.getByTestId('export-preflight-dialog')).toBeHidden();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();

    // Step 8: Save & export (File tab) -> Step 9: Quick Find (Ctrl+K) -> Finish.
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '8');
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '9');
    await expect(page.getByTestId('tour-next')).toHaveText('Finish');
    await page.getByTestId('tour-next').click();
    await expect(page.getByTestId('tour-bar')).toBeHidden();
    await expect(studio).toHaveAttribute('data-quire-tour-step', '');
  });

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

    // Switch to Sheets view and click Chapter 2 -> stays in Sheets and jumps to its sheet!
    await page.getByTestId('view-mode-imposed').click();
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
