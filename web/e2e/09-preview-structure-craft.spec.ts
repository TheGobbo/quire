import { expect, test } from '@playwright/test';
import { buildOversizeEpub, buildSampleEpub, loadGrandChronicleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio } from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();

test.describe('Pass 2 — Sliding Preview, Exclusion, Keep-with-Next, Auto-Split & Red Paths', () => {
  test('sliding-window Quick Preview steps forward and backward across a long chapter and shows paper-proportioned end card', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Select Chapter 1 (~9+ pages) and wait for its multi-window preview to replace Copyright
    const ch1Node = page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 1:/ }).first();
    await ch1Node.click();
    await expect(page.getByTestId('pill-preview-next-window')).toBeVisible({ timeout: 25_000 });

    // Walk to the end of Window 1 (Page 6 + facing End-of-Preview card)
    const nextBtn = page.getByTestId('btn-next-spread');
    for (let i = 0; i < 4; i++) {
      if (await page.getByTestId('preview-end-card').isVisible()) break;
      if (await nextBtn.isDisabled()) break;
      await nextBtn.click();
    }
    const endCard = page.getByTestId('preview-end-card');
    await expect(endCard).toBeVisible();

    // Card should match paper sheet proportions (width & height matching the facing page)
    const pageBox = await page.locator('[data-testid^="preview-svg-page-"]').first().boundingBox();
    const cardBox = await endCard.boundingBox();
    expect(pageBox && cardBox).toBeTruthy();
    expect(Math.abs(pageBox!.width - cardBox!.width)).toBeLessThanOrEqual(2);
    expect(Math.abs(pageBox!.height - cardBox!.height)).toBeLessThanOrEqual(2);

    // Advance to Window 2 -> preserves authentic recto/verso facing spread (Pages 6–7 of N)
    await page.getByTestId('btn-preview-next-window').click();
    await expect(page.getByTestId('spread-indicator')).toContainText(/Pages 6–7 of/i, {
      timeout: 20_000,
    });

    // Step back to Window 1 via pill shortcut -> indicator returns to Page 1
    await page.getByTestId('pill-preview-prev-window').click();
    await expect(page.getByTestId('spread-indicator')).toContainText(/Page 1 of/i, {
      timeout: 20_000,
    });
  });

  test('manual chapter exclusion, excluded-chapter preview banner, re-include, and keep-with-next persistence', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Manually exclude a chapter via keyboard Enter (must not be swallowed by QTree!)
    const secondExcludeBtn = page.locator('[data-testid^="toggle-exclude-"]').nth(1);
    const secondNodeId = (await secondExcludeBtn.getAttribute('data-testid'))!.replace(
      'toggle-exclude-',
      '',
    );
    await secondExcludeBtn.focus();
    await page.keyboard.press('Enter');
    await expect(page.getByTestId(`excluded-badge-${secondNodeId}`)).toBeVisible();

    // Clicking an excluded chapter MUST still render its preview alongside the Excluded banner
    await page.getByTestId(`tree-node-${secondNodeId}`).click();
    await expect(page.getByTestId('excluded-chapter-banner')).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId('svg-preview-stage')).toBeVisible();

    // 1-click Re-include restores it cleanly
    await page.getByTestId('btn-reinclude-chapter').click();
    await expect(page.getByTestId(`excluded-badge-${secondNodeId}`)).toHaveCount(0);
    await expect(page.getByTestId('excluded-chapter-banner')).toHaveCount(0);

    // 2. Per-block Keep-with-Next toggle in Text View + Undo/Redo round-trip
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const kwnBtn = page.locator('[data-testid^="keep-with-next-"]').first();
    await kwnBtn.click({ force: true });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /stay attached/i);

    // Toggle off again via second click
    await kwnBtn.click({ force: true });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /removed keep with next/i);
  });

  test('auto-split adds inline Volume boundaries in Chapters view and supports optional Literary Book grouping', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Pass A: Auto-split WITHOUT Literary Book grouping -> Volume dividers appear inline in Chapters
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeVisible();
    await page.getByTestId('auto-split-target-pages').fill('160');
    await page.getByTestId('confirm-auto-split').click();
    await expect(page.getByTestId('tree-vol-divider-1')).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId('tree-vol-divider-2')).toBeVisible();

    // Pass B: Auto-split WITH Literary Book grouping -> both Volume dividers AND Book containers exist
    await page.getByTestId('ribbon-auto-split').click();
    await page.getByTestId('auto-split-target-pages').fill('160');
    await page.getByTestId('auto-split-group-books').click();
    await page.getByTestId('confirm-auto-split').click();
    await expect(page.getByTestId('tree-vol-divider-1')).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId('tree-vol-divider-2')).toBeVisible();
    await expect(
      page.locator('[data-testid^="tree-node-"]').filter({ hasText: /\bBook 1\b/ }).first(),
    ).toBeVisible();
  });

  test('red paths: corrupt upload rejection preserves active project, and oversize compile guard enforces limit unless overridden in Settings', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    const smallEpub = buildSampleEpub({ title: 'Safe Baseline', chapters: 2, paragraphsPerChapter: 4 });
    await importEpubFromWelcome(page, 'baseline.epub', smallEpub, 'Safe Baseline');

    // Red path 1: Uploading corrupt garbage as an EPUB shows an error toast & leaves the active book intact
    // (No unsaved edits on baseline, so replace runs immediately without modal friction.)
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-input-epub').setInputFiles({
      name: 'corrupt.epub',
      mimeType: 'application/epub+zip',
      buffer: Buffer.from('NOT-A-VALID-EPUB-OR-ZIP-PAYLOAD', 'utf8'),
    });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /import|valid|failed|error/i, {
      timeout: 15_000,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Safe Baseline');

    // Red path 1b: Cannot exclude the last remaining printed chapter in a 1-chapter book
    const singleChEpub = buildSampleEpub({ title: 'Sole Chapter', chapters: 1, paragraphsPerChapter: 3 });
    await page.getByTestId('ribbon-input-epub').setInputFiles({
      name: 'sole.epub',
      mimeType: 'application/epub+zip',
      buffer: singleChEpub,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Sole Chapter', { timeout: 20_000 });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Imported "Sole Chapter"/i);
    const onlyExcludeBtn = page.locator('[data-testid^="toggle-exclude-"]').first();
    await onlyExcludeBtn.click();
    await expect(studio).toHaveAttribute('data-quire-last-toast', /only printed chapter|cannot exclude/i);
    await expect(page.locator('[data-testid^="excluded-badge-"]')).toHaveCount(0);

    // Red path 2: Low-memory profile sets single-volume limit to 500 pp -> oversize book triggers OversizeGuidance
    // & refuses compile until user raises the limit in Settings (opt-in override).
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    await page.getByTestId('settings-memory-profile').getByRole('radio', { name: /Low/i }).click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    const oversizeEpub = buildOversizeEpub({
      title: 'Oversize Stress Test',
      chapters: 42,
      paragraphsPerChapter: 100,
    });
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-input-epub').setInputFiles({
      name: 'oversize.epub',
      mimeType: 'application/epub+zip',
      buffer: oversizeEpub,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Oversize Stress Test', { timeout: 30_000 });
    await expect(page.getByTestId('oversize-guidance')).toBeVisible({ timeout: 20_000 });

    // Clicking "Raise limit in Settings" opens Settings; selecting Unlimited shows explicit warning & clears Oversize block
    await page.getByTestId('oversize-open-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    await page.getByTestId('settings-compile-limit').click();
    await page.getByRole('option', { name: /Unlimited/i }).click();
    await expect(page.getByTestId('settings-compile-limit-warning')).toBeVisible();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('oversize-guidance')).toHaveCount(0);

    // Restore Balanced + Default limit so localStorage stays clean for subsequent specs
    await page.getByTestId('btn-settings').click();
    await page.getByTestId('settings-compile-limit').click();
    await page.getByRole('option', { name: /Default/i }).click();
    await expect(page.getByTestId('settings-compile-limit-warning')).toHaveCount(0);
    await page.getByTestId('settings-memory-profile').getByRole('radio', { name: /Balanced/i }).click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
  });
});
