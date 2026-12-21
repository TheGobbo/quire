import { expect, test } from './test';
import { buildOversizeEpub, buildSampleEpub, loadGrandChronicleEpub } from './fixtures';
import { importEpubFromWelcome, openOptionsSection, openPagePaper, openStudio, openTab } from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();

test.describe('Sliding Preview, Exclusion, Keep-with-Next, Auto-Split & Red Paths', () => {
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

    // Next past the chapter's last spread opens Chapter 2 on page 1; Previous there returns to
    // Chapter 1's last spread, without a compiled book.
    const indicator = page.getByTestId('spread-indicator');
    const lastSpread = /\b(\d+) of \1$/;
    await page.getByTestId('pill-preview-next-window').click();
    await expect(page.getByTestId('pill-preview-next-window')).toBeHidden({ timeout: 20_000 });
    await nextBtn.click();
    await expect(indicator).toHaveText(lastSpread);
    await nextBtn.click();
    const ch2Node = page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 2:/ }).first();
    await expect(ch2Node).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByTestId('pill-preview-prev-window')).toBeHidden({ timeout: 20_000 });
    await expect(indicator).toContainText(/Page 1 of/i);
    await page.getByTestId('btn-prev-spread').click();
    await expect(ch1Node).toHaveAttribute('aria-selected', 'true');
    await expect(indicator).toHaveText(lastSpread, { timeout: 20_000 });
    await expect(page.getByTestId('pill-preview-prev-window')).toBeVisible();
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

    // In Fit the spread refits below the in-flow banner: the page stays clear of the pager pill.
    const pageBottom = async () => {
      const boxes = await page
        .locator('[data-testid^="preview-svg-page-"]')
        .evaluateAll((els) => els.map((el) => el.getBoundingClientRect().bottom));
      return Math.max(...boxes);
    };
    await expect(page.getByTestId('btn-zoom-fit')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('[data-testid^="preview-svg-page-"]').first()).toBeVisible();
    const pillTop = (await page.getByTestId('preview-toolbar').boundingBox())!.y;
    await expect.poll(pageBottom).toBeLessThanOrEqual(pillTop);

    // Re-include restores it cleanly, and a double-click does not exclude it again.
    await page.getByTestId('btn-reinclude-chapter').dblclick();
    await expect(page.getByTestId(`excluded-badge-${secondNodeId}`)).toHaveCount(0);
    await expect(page.getByTestId('excluded-chapter-banner')).toHaveCount(0);
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '');
    await expect(page.getByTestId(`excluded-badge-${secondNodeId}`)).toHaveCount(0);

    // 2. Per-block Keep-with-Next toggle in Text View + Undo/Redo round-trip
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const first = page.locator('[data-testid^="block-card-"]').first();
    await first.hover();
    await first.locator('[data-testid^="block-actions-"]').click();
    await page.locator('[data-testid^="keep-with-next-"]').click();
    await expect(studio).toHaveAttribute('data-quire-last-toast', /stay attached/i);
    await first.locator('[data-testid^="keep-pin-"]').click();
    await expect(studio).toHaveAttribute('data-quire-last-toast', /removed keep with next/i);
  });

  test('auto-split shows one Physical Book folder per volume, and a second auto-split rebuilds the folders to match', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    const telemetry = page.getByTestId('status-telemetry');
    const folders = page.locator(
      '[data-testid^="book-folder-"]:not([data-testid^="book-folder-toggle-"])',
    );
    const autoSplit = async (targetPages: string) => {
      await page.getByTestId('ribbon-split-books').click();
      await expect(page.getByTestId('split-books-dialog')).toBeVisible();
      await page.getByTestId('split-target-pages').fill(targetPages);
      await page.getByTestId('split-target-pages').blur();
      await page.getByTestId('split-suggest').click();
      await page.getByTestId('confirm-split-books').click();
      await expect(page.getByTestId('split-books-dialog')).toBeHidden({ timeout: 20_000 });
    };
    const expectFoldersMatchVolumes = async (moreThan: number) => {
      await expect
        .poll(async () => Number(await telemetry.getAttribute('data-quire-status-volumes')), {
          timeout: 20_000,
        })
        .toBeGreaterThan(moreThan);
      const volumes = Number(await telemetry.getAttribute('data-quire-status-volumes'));
      await expect(folders).toHaveCount(volumes);
      for (let n = 1; n <= volumes; n++) {
        await expect(page.getByTestId(`book-folder-${n}`)).toContainText(`Book ${n}`);
      }
      return volumes;
    };

    // Pass A: one folder per physical book, each listing only its own chapters
    await openTab(page, 'manuscript');
    await autoSplit('160');
    const firstPass = await expectFoldersMatchVolumes(1);
    expect(firstPass).toBeGreaterThanOrEqual(2);
    await expect(
      page.getByTestId('book-tree-1').locator('[data-testid^="tree-node-"]').first(),
    ).toBeVisible();

    // Pass B: a smaller target re-splits the whole book; the folders follow the new volumes
    await autoSplit('100');
    const secondPass = await expectFoldersMatchVolumes(firstPass);
    await expect(page.getByTestId(`book-folder-${secondPass + 1}`)).toHaveCount(0);
  });

  test('red paths: corrupt upload rejection preserves active project, and oversize compile guard enforces limit unless overridden in Settings', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    const smallEpub = buildSampleEpub({ title: 'Safe Baseline', chapters: 2, paragraphsPerChapter: 4 });
    await importEpubFromWelcome(page, 'baseline.epub', smallEpub, 'Safe Baseline');

    // Red path 1: Uploading corrupt garbage as an EPUB shows an error toast & leaves the active book intact
    // (No unsaved edits on baseline, so replace runs immediately without modal friction.)
    await openTab(page, 'file');
    await page.getByTestId('input-import-file').setInputFiles({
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
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'sole.epub',
      mimeType: 'application/epub+zip',
      buffer: singleChEpub,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Sole Chapter', { timeout: 20_000 });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Imported "Sole Chapter"/i);
    const onlyExcludeBtn = page.locator('[data-testid^="toggle-exclude-"]').first();
    await onlyExcludeBtn.click();
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Each book needs a chapter.*Split into Books/);
    await expect(onlyExcludeBtn).toHaveAttribute('aria-checked', 'true');
    await expect(page.locator('[data-testid^="excluded-badge-"]')).toHaveCount(0);

    // Red path 2: Low-memory profile sets single-volume limit to 500 pp -> oversize book triggers OversizeGuidance
    // & refuses compile until user raises the limit in Settings (opt-in override).
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    await openOptionsSection(page, 'performance', 'settings-dialog');
    await page.getByTestId('settings-memory-profile').getByRole('radio', { name: /Low/i }).click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    const oversizeEpub = buildOversizeEpub({
      title: 'Oversize Stress Test',
      chapters: 42,
      paragraphsPerChapter: 100,
    });
    await openTab(page, 'file');
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'oversize.epub',
      mimeType: 'application/epub+zip',
      buffer: oversizeEpub,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Oversize Stress Test', { timeout: 30_000 });
    await expect(page.getByTestId('oversize-guidance')).toBeVisible({ timeout: 20_000 });

    // Clicking "Raise limit" opens Settings; selecting Unlimited shows explicit warning & clears Oversize block
    await page.getByTestId('oversize-open-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    const limit = page.getByTestId('settings-compile-limit');
    const before = (await limit.boundingBox())!;
    await limit.click();
    await page.getByRole('option', { name: /Unlimited/i }).click();
    await expect(page.getByTestId('settings-compile-limit-warning')).toBeVisible();
    const after = (await limit.boundingBox())!;
    expect(Math.abs(after.x - before.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(after.y - before.y)).toBeLessThanOrEqual(1);
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('oversize-guidance')).toHaveCount(0);

    // Restore Balanced + Default limit so localStorage stays clean for subsequent specs
    await page.getByTestId('btn-settings').click();
    await openOptionsSection(page, 'performance', 'settings-dialog');
    await page.getByTestId('settings-compile-limit').click();
    await page.getByRole('option', { name: /Default/i }).click();
    await expect(page.getByTestId('settings-compile-limit-warning')).toHaveCount(0);
    await page.getByTestId('settings-memory-profile').getByRole('radio', { name: /Balanced/i }).click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
  });
});

test('Inspector links leave an excluded preview and open the printed chapter without changing exclusions', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const studio = await openStudio(page);
  await id('input-import-file').setInputFiles({
    name: 'indices.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from([
      '# Opening', 'Front text.',
      '# Appendix', 'Keep this outside the book.',
      '# Index A', 'Apples, 3', 'Apricots, 5', 'Avocados, 8',
      '# Index B', 'Birds, 19', 'Boats, 21', 'Buildings, 22',
    ].join('\n\n')),
  });
  await id('toggle-exclude-2').press('Enter');
  await expect(id('excluded-badge-2')).toBeVisible();
  await expect(studio).toHaveAttribute('data-quire-busy', '');
  await id('ribbon-compile-book').click();
  await expect(id('spread-toolbar')).toBeVisible();
  await id('status-warnings').click();
  for (const [index, chapter] of [3, 4].entries()) {
    await id('tree-node-2').click();
    await expect(id('excluded-chapter-banner')).toBeVisible();
    const jump = id('inspector-warning-page').nth(index);
    const target = Number((await jump.innerText()).match(/\d+/)?.[0]);
    await jump.press('Enter');
    await expect(id(`spread-page-${target}`)).toBeVisible();
    await expect(id(`tree-node-${chapter}`)).toHaveAttribute('aria-selected', 'true');
    await expect(id('excluded-badge-2')).toBeVisible();
  }
});

for (const width of [390, 1366]) {
  test(`a printed warning opens its exact source near the end of a long chapter at ${width}px`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const studio = await openStudio(page, { width, height: 844 });
    const count = 2270;
    const target = count - 4;
    const paragraphs = Array.from({ length: count }, (_, i) =>
      `Folio ${i + 1} wraps each book in cloth.${i === target ? ' \ue222' : ''}`);
    await id('input-import-file').setInputFiles({
      name: 'inventory.md', mimeType: 'text/markdown',
      buffer: Buffer.from(['# Inventory', ...paragraphs].join('\n\n')),
    });
    await expect(id('preview-svg-page-1')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    if (!await id('ribbon-compile-book').isVisible()) await id('ribbon-tab-design').click();
    await id('ribbon-compile-book').click();
    await expect(id('spread-toolbar')).toBeVisible({ timeout: 25_000 });
    await id('status-warnings').click();
    const link = id('inspector-warning-page');
    await expect(link).toHaveAttribute('data-inspector-block', String(target));
    await link.click();
    await id('view-mode-edit').click();
    const paragraph = id(`block-prose-1-${target}`);
    await expect(paragraph).toBeInViewport();
    await expect(id(`block-card-1-${target}`)).toHaveClass(/Focused/);
    await expect(paragraph).toHaveText(paragraphs[target]);
    await expect(id('block-prose-1-0')).toHaveCount(0);
    await id('btn-load-earlier-blocks').click();
    await expect(id(`block-prose-1-${target - 90}`)).toBeAttached();
    await expect(paragraph).toHaveText(paragraphs[target]);
    if (width === 390) {
      await id('phone-return-back').click();
      await expect(link).toBeFocused();
    }
    const edit = page.locator('[data-testid^="inspector-warning-text-"]');
    await edit.click();
    await expect(paragraph).toBeInViewport();
    if (width === 390) {
      await id('phone-return-back').click();
      await expect(edit).toBeFocused();
    }
  });

  test(`Inspector links keep the named chapter when several share a page at ${width}px`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const studio = await openStudio(page, { width, height: 844 });
    await id('input-import-file').setInputFiles({
      name: 'indices.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from([
        '# Opening', 'Front text.',
        '# Index A', 'Apples, 3', 'Apricots, 5', 'Avocados, 8',
        '# Index B', 'Birds, 19', 'Boats, 21', 'Buildings, 22',
      ].join('\n\n')),
    });
    await id('preview-svg-page-1').waitFor();
    await id('ribbon-tab-design').click();
    await id('btn-more-typeset-options').click();
    await openOptionsSection(page, 'opener');
    await id('select-chapter-start').click();
    await page.getByRole('option', { name: /Same page/i }).click();
    await page.keyboard.press('Escape');
    await expect(id('typeset-craft-dialog')).toBeHidden();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    if (!await id('ribbon-compile-book').isVisible()) await id('ribbon-tab-design').click();
    await id('ribbon-compile-book').click();
    await expect(id('spread-toolbar')).toBeVisible();
    await id('status-inspector-toggle').click();
    const links = id('inspector-warning-page');
    await expect(links).toHaveCount(2);
    const target = await links.last().getAttribute('data-inspector-page');
    await expect(links.first()).toHaveAttribute('data-inspector-page', target!);
    await links.last().click();
    const printed = id(`spread-page-${target}`);
    await expect(printed).toBeVisible();
    if (width === 390) {
      await expect(id('phone-return-pos')).toHaveText('2 of 2');
      await id('phone-return-back').click();
      await expect(links.last()).toBeFocused();
      await links.last().click();
      await id('phone-return-next').click();
      await id('view-mode-edit').click();
      await expect(id('block-prose-2-0')).toHaveText('Apples, 3');
    } else {
      await expect(id('tree-node-3')).toHaveAttribute('aria-selected', 'true');
      await printed.dblclick();
      await expect(id('block-prose-3-0')).toHaveText('Birds, 19');
      await links.first().click();
      await id('view-mode-edit').click();
      await expect(id('block-prose-2-0')).toHaveText('Apples, 3');
    }
  });

  test(`Inspector actions focus the affected book option or ribbon field at ${width}px`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width, height: 844 });
    await id('input-import-file').setInputFiles({
      name: 'code.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(['# Code', '', '```', 'A'.repeat(160), '```'].join('\n')),
    });
    const pagePaper = await openPagePaper(page, 'margins');
    const bottom = id('input-margin-bottom-dialog');
    await bottom.fill('4');
    await bottom.press('Enter');
    await id('page-paper-close').click();
    await expect(pagePaper).toBeHidden();
    if (!(await id('ribbon-compile-book').isVisible())) await id('ribbon-tab-design').click();
    await id('ribbon-compile-book').click();
    await expect(id('spread-toolbar')).toBeVisible();
    await id('status-inspector-toggle').click();
    const warnings = id('inspector-section-warnings');
    await warnings.getByRole('button', { name: 'Monospace font', exact: true }).click();
    await expect(id('select-code-font')).toBeFocused();
    await expect(id('select-code-font')).toBeInViewport();
    await page.keyboard.press('Escape');
    await expect(id('typeset-craft-dialog')).toBeHidden();
    await warnings.getByRole('button', { name: 'Bottom margin', exact: true }).click();
    await expect(id('input-margin-bottom-dialog')).toBeFocused();
    await expect(id('input-margin-bottom-dialog')).toBeInViewport();
    await page.keyboard.press('Escape');
    await expect(pagePaper).toBeHidden();
    await warnings.getByRole('button', { name: 'Font size', exact: true }).click();
    await expect(id('input-font-size')).toBeFocused();
    await expect(id('input-font-size')).toBeInViewport();
  });
}
