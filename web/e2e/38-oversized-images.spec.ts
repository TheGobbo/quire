import { buildMonochromePng, buildSampleEpub, buildSamplePdf, buildSamplePng } from './fixtures';
import {
  confirmPrintCheck, importEpubFromWelcome, importPdfFromWelcome, openOptionsSection, openStudio, readDownloadBuffer,
} from './helpers';
import { expect, type Page, test } from './test';

// The square sits in the lower left of page 1, the right half of the first folio.
// A visible canvas or a resolved render also occurs when PDF.js drops the whole scan.
async function expectScan(page: Page, stage: 'imposed-sheet-stage' | 'spread-stage', gray: number) {
  const canvas = page.getByTestId(stage).locator('canvas').first();
  await expect(canvas).toBeVisible();
  await expect.poll(() => canvas.evaluate((el: HTMLCanvasElement, x) => {
    const ctx = el.getContext('2d')!;
    return [...ctx.getImageData(el.width * x, el.height * 2 / 3, 1, 1).data];
  }, stage === 'spread-stage' ? 1 / 3 : 2 / 3)).toEqual([gray, gray, gray, 255]);
}

for (const scan of ['jpeg2000', 'group4'] as const) {
  test(`PDF proofs paint ${scan} scans on both the sheet and the reading page`, async ({ page }) => {
    await openStudio(page);
    const pdf = buildSamplePdf({ title: 'Scanned page', scan });
    await importPdfFromWelcome(page, 'scanned.pdf', pdf, 'Scanned page');

    await expectScan(page, 'imposed-sheet-stage', 0);
    await page.getByTestId('view-mode-spread').click();
    await expectScan(page, 'spread-stage', 0);
    await expect(page.getByTestId('pdf-preview-image-warning')).toHaveCount(0);
  });
}

for (const kind of ['SMask', 'Mask'] as const) {
  test(`the preview budget includes both dimensions of a PDF /${kind} composite`, async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.memoryProfile', 'low_memory'));
    await openStudio(page);
    const id = (name: string) => page.getByTestId(name);
    // Each input fits on its own. The combined bitmap takes its long axes from different images.
    const wide = { width: 2001, height: 100 };
    const tall = { width: 100, height: 2000 };
    const scan = kind === 'SMask'
      ? { ...wide, mask: { kind, ...tall } }
      : { ...tall, mask: { kind, ...wide } };
    const pdf = buildSamplePdf({ title: 'Masked', scan });
    await importPdfFromWelcome(page, 'masked.pdf', pdf, 'Masked');
    await expect(id('pdf-preview-image-warning')).toContainText('Front');
    await id('view-mode-spread').click();
    await expect(id('pdf-preview-image-warning')).toContainText('p. 1');
    await id('btn-settings').click();
    await openOptionsSection(page, 'performance', 'settings-dialog');
    await id('memory-profile-balanced').click();
    await id('settings-dialog').getByRole('button', { name: 'Close' }).click();
    await expectScan(page, 'spread-stage', 96);
    await expect(id('pdf-preview-image-warning')).toHaveCount(0);
  });
}

test('PDF previews report scans beyond the current memory profile without blocking print', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('quire.memoryProfile', 'low_memory'));
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const notice = id('pdf-preview-image-warning');
  const pdf = buildSamplePdf({ title: 'Scan', scan: { width: 2001, height: 2000 } });
  await importPdfFromWelcome(page, 'scan.pdf', pdf, 'Scan');
  await expect(id('imposed-sheet-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toContainText('4 MP');
  await expect(notice).toContainText('Front');
  const output = page.waitForEvent('download');
  await id('ribbon-impose-download').click();
  await confirmPrintCheck(page);
  const imposed = await readDownloadBuffer(await output);
  expect(imposed.toString('latin1')).toMatch(/\/Width\s+2001\b/);

  await id('view-mode-spread').click();
  await expect(id('spread-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toContainText('4 MP');
  await expect(notice).toContainText('p. 1');
  await id('btn-settings').click();
  await openOptionsSection(page, 'performance', 'settings-dialog');
  await id('memory-profile-balanced').click();
  await id('settings-dialog').getByRole('button', { name: 'Close' }).click();
  await expectScan(page, 'spread-stage', 96);
  await expect(notice).toHaveCount(0);
  await id('view-mode-imposed').click();
  await expectScan(page, 'imposed-sheet-stage', 96);
  await expect(notice).toHaveCount(0);
});

test('an inline scan marks only the affected sheet and spread, including on a return visit', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('quire.memoryProfile', 'low_memory'));
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const notice = id('pdf-preview-image-warning');
  const pdf = buildSamplePdf({ title: 'Inline', scan: { width: 2001, height: 2000, inline: true } });
  await importPdfFromWelcome(page, 'inline.pdf', pdf, 'Inline');
  await expect(notice).toContainText('Front');
  await id('btn-next-sheet').click();
  await id('btn-next-sheet').click();
  await expect(notice).toHaveCount(0);
  await id('btn-prev-sheet').click();
  await id('btn-prev-sheet').click();
  await expect(notice).toContainText('Front');
  await id('view-mode-spread').click();
  await expect(notice).toContainText('p. 1');
  await id('btn-next-spread').click();
  await expect(notice).toHaveCount(0);
  await id('btn-prev-spread').click();
  await expect(notice).toContainText('p. 1');
});

test('a small SVG with a large embedded scan is flagged where its raster is painted', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('quire.memoryProfile', 'low_memory'));
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const notice = id('pdf-preview-image-warning');
  const data = buildMonochromePng(2001, 2000).toString('base64');
  const illustration = Buffer.from(
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="360" height="360">' +
    `<image width="360" height="360" xlink:href="data:image/png;base64,${data}"/></svg>`,
  );
  const epub = buildSampleEpub({ chapters: 1, paragraphsPerChapter: 1, imageFilename: 'plate.svg', illustration });
  await importEpubFromWelcome(page, 'plate.epub', epub, 'The Bindery Chronicles');
  await id('ribbon-tab-typeset').click();
  await id('ribbon-compile-book').click();
  await expect(id('spread-stage').locator('canvas').first()).toBeVisible();
  await expect(notice).toHaveCount(0);
  await id('btn-next-spread').click();
  await expect(notice).toContainText('p. 3');
  await expect(notice).toContainText('4 MP');
  await id('btn-prev-spread').click();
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
  await expect(id('preflight-problems')).toContainText('64 MP');
  await expect(preflight.locator('li')).toHaveCount(1);
  await expect(id('preflight-download-anyway')).toHaveCount(0);
  await id('preflight-inspect').click();
  await expect(id('inspector-tab-images')).toHaveAttribute('aria-expanded', 'true');
  await id('inspector-section-images').getByRole('button', { name: /Illustrations/ }).click();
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
