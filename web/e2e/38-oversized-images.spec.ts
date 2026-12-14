import { buildMonochromePng, buildSampleEpub, buildSamplePdf, buildSamplePng } from './fixtures';
import { importEpubFromWelcome, importPdfFromWelcome, openOptionsSection, openStudio, readDownloadBuffer } from './helpers';
import { expect, test } from './test';

test('PDF previews report scans beyond the current memory profile without blocking print', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('quire.memoryProfile', 'low_memory'));
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const notice = id('pdf-preview-image-warning');
  const pdf = buildSamplePdf({ title: 'Scan', scan: { width: 2001, height: 2000 } });
  await importPdfFromWelcome(page, 'scan.pdf', pdf, 'Scan');
  await expect(id('imposed-sheet-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toContainText('4 MP');
  const output = page.waitForEvent('download');
  await id('ribbon-impose-download').click();
  const imposed = await readDownloadBuffer(await output);
  expect(imposed.toString('latin1')).toMatch(/\/Width\s+2001\b/);

  await id('view-mode-spread').click();
  await expect(id('spread-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toContainText('4 MP');
  await id('btn-settings').click();
  await openOptionsSection(page, 'performance', 'settings-dialog');
  await id('memory-profile-balanced').click();
  await id('settings-dialog').getByRole('button', { name: 'Close' }).click();
  await expect(id('spread-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toHaveCount(0);
  await id('view-mode-imposed').click();
  await expect(id('imposed-sheet-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toHaveCount(0);
});

test('a small compressed scan over the pixel budget stays recoverable and blocks final printing until hidden', async ({ page }) => {
  const illustration = buildMonochromePng(8001, 8000);
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await importEpubFromWelcome(page, 'scan.epub', buildSampleEpub({ illustration }), 'The Bindery Chronicles');
  await id('ribbon-tab-file').click();
  await id('ribbon-export-reading-pdf').click();
  const preflight = id('export-preflight-dialog');
  await expect(preflight).toBeVisible();
  await expect(preflight).toContainText('64 MP');
  await expect(preflight.locator('li')).toHaveCount(1);
  await expect(id('preflight-download-anyway')).toHaveCount(0);
  await id('preflight-inspect').click();
  await expect(id('inspector-tab-images')).toHaveAttribute('aria-expanded', 'true');
  await page.getByRole('button', { name: 'Illustrations', exact: true }).last().click();
  const dialog = id('images-dialog');
  await expect(dialog).toBeVisible();
  await expect(id('image-dpi-hint')).toContainText('64 MP');
  await expect(id('image-preview-stage').locator('img')).toHaveCount(0);
  await expect(id('image-stage-surface')).not.toHaveAttribute('aria-busy', 'true');

  const original = page.waitForEvent('download');
  await id('image-download-one').click();
  expect(await readDownloadBuffer(await original)).toEqual(illustration);

  await id('image-placement-control').getByRole('radio', { name: 'Hidden' }).click();
  await expect(id('image-hidden-pill')).toBeVisible();
  await id('images-close').click();
  await expect(dialog).toBeHidden();
  await id('ribbon-tab-file').click();
  const output = page.waitForEvent('download');
  await id('ribbon-export-reading-pdf').click();
  expect((await readDownloadBuffer(await output)).subarray(0, 5).toString()).toBe('%PDF-');
  await expect(preflight).toBeHidden();
});

test('a rejected replacement explains the pixel limit and keeps the original editable', async ({ page }) => {
  const original = buildSamplePng(96, 96);
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await importEpubFromWelcome(page, 'art.epub', buildSampleEpub({ illustration: original }), 'The Bindery Chronicles');
  await id('ribbon-tab-edit').click();
  await id('ribbon-open-images').click();
  const replace = (buffer: Buffer) => id('image-replace-file-input').setInputFiles({
    name: 'replacement.png', mimeType: 'image/png', buffer,
  });
  await replace(buildMonochromePng(8001, 8000));
  await expect(id('toast-stack')).toContainText('64 MP');
  const saved = page.waitForEvent('download');
  await id('image-download-one').click();
  expect(await readDownloadBuffer(await saved)).toEqual(original);
  await replace(buildSamplePng(750, 750));
  await expect(id('images-dialog')).toContainText('750×750');
  await expect(id('image-preview-stage').locator('img').first()).toHaveJSProperty('naturalWidth', 750);
});
