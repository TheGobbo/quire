import { buildSampleEpub, buildSamplePdf } from './fixtures';
import {
  dismissVisibleNotices,
  expectBackLayerReleased,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openStudio,
} from './helpers';
import { expect, type Locator, test } from './test';

test.describe('Cross-engine Studio smoke', () => {
  test('Save respects modal focus, applies the active paragraph and reopens one saved book', async ({ page }, info) => {
    const id = (name: string) => page.getByTestId(name);
    const native = info.project.name === 'local-native';
    const downloads: string[] = [];
    let checkpoints = 0;
    page.on('download', (download) => downloads.push(download.suggestedFilename()));
    page.on('request', (req) => {
      if (req.url().endsWith('/mcp') && req.method() === 'POST' &&
          req.postDataJSON()?.params?.name === 'save_to_bookshelf') checkpoints++;
    });
    const studio = await openStudio(page);
    const title = 'The saved proof';
    await importEpubFromWelcome(page, 'proof.epub', buildSampleEpub({ title, chapters: 1 }), title);
    await id('view-mode-edit').click();
    await id('block-prose-1-0').click();
    const editor = id('block-editor-1-0');
    await editor.fill('First correction');
    await id('btn-settings').click();
    await expect(id('settings-dialog').locator(':focus')).toHaveCount(1);
    await page.keyboard.press('ControlOrMeta+s');
    await expect(id('settings-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(id('settings-dialog')).toBeHidden();
    await expect(editor).toHaveValue('First correction');
    await editor.press('ControlOrMeta+s');
    await expect(studio).toHaveAttribute('data-quire-last-toast',
      native ? /Saved .+ to the Local Bookshelf/ : /Saved in this browser.*\.quire/);
    await expect(editor).toHaveValue('First correction');
    expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry())).toMatchObject({
      hasUnsavedChanges: false, textDraftCount: 0,
    });
    await editor.press('Escape');
    await expect(id('block-prose-1-0')).toHaveText('First correction');
    // Reload directly so Home cannot flush a write that Save missed.
    await page.reload();
    const books = page.locator('[data-testid^="welcome-shelf-open-"]');
    await expect(books).toHaveText([title]);
    await books.click();
    await id('view-mode-edit').click();
    await expect(id('block-prose-1-0')).toHaveText('First correction');
    expect(downloads).toEqual([]);
    expect(checkpoints).toBe(native ? 1 : 0);
  });

  test('keyboard users can read overflowing dialog text and tab to the next action', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const desktop = { width: 1366, height: 768 };
    async function checkReadingOrder(opener: Locator, dialog: Locator, firstAction?: Locator) {
      const dismiss = dialog.locator('[data-q-dialog-dismiss]');
      const next = firstAction ?? dismiss;
      const body = dialog.getByRole('region');
      await opener.press('Enter');
      await expect(dismiss).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();

      await page.setViewportSize({ width: 760, height: 320 });
      // The dialog title comes first; a dialog's own section headings follow it.
      await expect(body).toHaveAccessibleName(await dialog.getByRole('heading').first().innerText());
      await dismiss.press('Tab');
      await expect(body).toBeFocused();
      await page.keyboard.press('End');
      await expect.poll(() =>
        body.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop),
      ).toBeLessThan(1);
      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();
      await expect(next).toBeInViewport({ ratio: 1 });
      await page.keyboard.press('Shift+Tab');
      await expect(body).toBeFocused();
      await page.keyboard.press('Home');
      await expect.poll(() => body.evaluate((el) => el.scrollTop)).toBe(0);

      await page.setViewportSize(desktop);
      await expect(body).toHaveCount(0);
      await dismiss.press('Tab');
      await expect(next).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
      await expect(opener).toBeFocused();
    }

    await openStudio(page, desktop);
    await checkReadingOrder(id('welcome-format-guide-toggle'), id('welcome-format-guide'));
    const pdf = buildSamplePdf({ pages: 8, missingStampPages: [1, 2, 3, 4, 5, 6] });
    await importPdfFromWelcome(page, 'stamps.pdf', pdf, 'The Typeset Monograph');
    await expect(id('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    // Change, beside the first print choice, is the first action in the check's body.
    await checkReadingOrder(id('ribbon-impose-download'), id('export-preflight-dialog'), id('preflight-change-sides'));
  });

  test('holding Enter or Escape cannot activate the next dialog or its opener', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const hold = async (key: 'Enter' | 'Escape', target: Locator) => {
      try {
        await page.keyboard.down(key);
        await expect(target).toBeFocused();
        await page.keyboard.down(key);
        await expect(target).toBeFocused();
      } finally {
        await page.keyboard.up(key);
      }
    };
    await openStudio(page);
    const settings = id('btn-settings');
    await settings.focus();
    await hold('Enter', id('settings-dialog').locator('[data-q-dialog-dismiss]'));
    await hold('Enter', settings);

    await id('input-import-file').setInputFiles({
      name: 'proof.md', mimeType: 'text/markdown', buffer: Buffer.from('# Proof\n\nOriginal\n'),
    });
    await id('tree-node-1').click();
    await id('view-mode-edit').click();
    await id('block-prose-1-0').click();
    const editor = id('block-editor-1-0');
    await editor.fill('Revised');
    await page.keyboard.press('ControlOrMeta+k');
    await expect(id('command-palette-input')).toBeFocused();
    await hold('Escape', editor);
    await page.keyboard.press('Escape');
    await expect(id('cancel-block-1-0')).toBeFocused();
    await expect(editor).toHaveValue('Revised');
  });

  test('native undo stays in the active dialog and resumes in the manuscript after cancel', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await id('input-import-file').setInputFiles({
      name: 'proof.md', mimeType: 'text/markdown', buffer: Buffer.from('# Proof\n\nOriginal\n'),
    });
    await id('tree-node-1').click();
    await id('view-mode-edit').click();
    await id('block-prose-1-0').click();
    const editor = id('block-editor-1-0');
    await editor.fill('Revised');

    await id('btn-settings').click();
    await expect(id('settings-dialog').locator(':focus')).toHaveCount(1);
    await page.keyboard.press('ControlOrMeta+z');
    await expect(editor).toHaveValue('Revised');
    await page.keyboard.press('Escape');
    await expect(id('settings-dialog')).toHaveCount(0);
    await editor.press('ControlOrMeta+z');
    await expect(editor).toHaveValue('Original');
    await editor.press('ControlOrMeta+Shift+z');
    await expect(editor).toHaveValue('Revised');

    await page.keyboard.press('ControlOrMeta+k');
    const query = id('command-palette-input');
    await query.fill('settings');
    await query.press('ControlOrMeta+z');
    await expect(query).toHaveValue('');
    await query.press('ControlOrMeta+z');
    await expect(editor).toHaveValue('Revised');
    await expect(query).toBeFocused();
  });

  test('narrowing with a pinned pane keeps one Back press per visible layer', async ({ page }) => {
    const desktop = { width: 1366, height: 768 };
    const phone = { width: 390, height: 844 };
    const id = (name: string) => page.getByTestId(name);
    const toggle = id('toggle-left-pane');
    const drawer = id('left-pane-drawer');
    const review = id('export-preflight-dialog');
    const studio = await openStudio(page, desktop);
    const pdf = buildSamplePdf({ pages: 8, missingStampPages: [3] });
    await importPdfFromWelcome(page, 'review.pdf', pdf, 'The Typeset Monograph');
    await expect(id('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await id('ribbon-impose-download').click();
    await expect(review).toBeVisible();
    await page.setViewportSize(phone);
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(drawer).toHaveCount(0);
    await expect(review.locator(':focus')).toHaveCount(1);
    await page.goBack();
    await expect(review).toHaveCount(0);
    await expectBackLayerReleased(page);
    await expect(studio).toBeVisible();

    await toggle.press('Enter');
    await expect(drawer.locator(':focus')).toHaveCount(1);
    await page.goBack();
    await expect(drawer).toHaveCount(0);
    await expectBackLayerReleased(page);
    await expect(toggle).toBeFocused();
    await page.setViewportSize(desktop);
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  });

  test('boots cleanly with zero console errors, imports an EPUB, compiles, renders spread and sheets, and passes auditLayout', async ({
    page,
  }, testInfo) => {
    // Verify the landing shell on web projects (Local Native serves Studio directly at `/`).
    if (testInfo.project.name !== 'local-native') {
      await page.setViewportSize({ width: 1366, height: 860 });
      await page.goto('/');
      await expect(page).toHaveTitle(/Quire/i);
      await expect(page.getByTestId('landing-open-studio')).toBeVisible();
    }

    await openStudio(page, { width: 1366, height: 860 });

    const sample = buildSampleEpub({
      title: 'Cross-Engine Codex',
      chapters: 3,
      paragraphsPerChapter: 6,
    });
    await importEpubFromWelcome(page, 'cross-engine.epub', sample, 'Cross-Engine Codex');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 40_000 });

    // Full compile settles to ready with real page counts.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
    expect(compiled.pages).toBeGreaterThan(0);

    // Imposed Sheets view renders cleanly across all browser engines.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    const sheetsTelemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    expect(sheetsTelemetry.sheets).toBeGreaterThan(0);

    // Compiled Spread view returns cleanly and passes the layout, contrast, and occlusion audit.
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('spread-toolbar')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('spread-page-1')).toBeVisible({ timeout: 30_000 });
    await dismissVisibleNotices(page);
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.horizontalOverflows).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);
    expect(audit.overlappingControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.runtimeErrors).toEqual([]);
  });
});
