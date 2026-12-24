import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from './test';
import { buildContentReferencesPdf, buildFontProofPdf, buildPageTreePdf, buildSampleEpub, buildSamplePdf, extractZipEntries } from './fixtures';
import {
  chooseExport,
  confirmPrintCheck,
  importPdfFromWelcome,
  markPrinterChecked,
  openOptionsSection,
  openTab,
  readDownloadBuffer,
  showSignaturesView,
} from './helpers';
import { withImpositionReplies } from './impositionReplies';
import { whilePending } from './pendingOperation';

const SAMPLE_EPUB = buildSampleEpub({
  title: 'Crossmode Test Book',
  chapters: 2,
  paragraphsPerChapter: 4,
});

const SAMPLE_PDF_16 = buildSamplePdf({
  pages: 16,
  widthMm: 148,
  heightMm: 210,
  title: 'The Typeset Monograph',
  author: 'Aldus Press',
});

const OVERSIZE_PDF = buildSamplePdf({
  pages: 8,
  widthMm: 220,
  heightMm: 290,
  title: 'Oversize Folio Plate',
});

// Landscape A5 pages lie across the portrait cells of A4 Folio and shrink to 70.71%.
const LANDSCAPE_PDF = buildSamplePdf({
  pages: 8,
  widthMm: 210,
  heightMm: 148,
  title: 'Landscape Calendar',
});

const NO_TITLE_PDF_32 = (() => {
  const buf = buildSamplePdf({
    pages: 32,
    widthMm: 148,
    heightMm: 210,
    title: 'TEMP_PLACEHOLDER_TITLE',
  });
  // Blank out the /Title literal while keeping exact byte length so xref offsets remain valid.
  const replaced = buf.toString('latin1').replace('(TEMP_PLACEHOLDER_TITLE)', '(                      )');
  return Buffer.from(replaced, 'latin1');
})();

async function expectFontProof(page: Page, stage: string) {
  const canvas = page.getByTestId(stage).locator('canvas').first();
  await expect(canvas).toBeVisible();
  // Exclude the fold. A missing CMap can leave an empty line and system
  // dingbats can turn monochrome proof marks into color emoji.
  await expect.poll(() => canvas.evaluate((el: HTMLCanvasElement, imposed) => {
    const ctx = el.getContext('2d')!;
    const w = imposed ? el.width / 2 : el.width;
    return [0.25, 0.5, 0.75].map((baseline) => {
      const { data } = ctx.getImageData(el.width - w * 0.95, el.height * (baseline - 0.08), w * 0.9, el.height * 0.1);
      let ink = false;
      for (let i = 0; i < data.length; i += 4) {
        if (data[i + 3] === 0) continue;
        if (data[i] !== data[i + 1] || data[i] !== data[i + 2]) return 'color';
        if (data[i] < 128) ink = true;
      }
      return ink ? 'black' : 'blank';
    });
  }, stage === 'imposed-sheet-stage')).toEqual(['black', 'black', 'black']);
  await expect(page.getByTestId('pdf-preview-resource-warning')).toHaveCount(0);
}

test.describe('Direct PDF Import & Imposition Workflow (Dual Runtime)', () => {
  test('PDF proofs inherit the nearest page attributes through nulls and honor local overrides', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.goto('/studio');
    const source = buildPageTreePdf();
    await importPdfFromWelcome(page, 'tree.pdf', source, 'Page tree');
    const marks = (stage: string) => id(stage).locator('canvas').first().evaluate((canvas) => {
      const { width, height } = canvas;
      if (!width || !height) return null;
      const pixels = canvas.getContext('2d')!.getImageData(0, 0, width, height).data;
      const colors = new Set<string>();
      for (let i = 0; i < pixels.length; i += 4) {
        const r = pixels[i], g = pixels[i + 1], b = pixels[i + 2];
        if (r > 220 && g < 40 && b < 40) colors.add('art');
        if (g > 220 && r < 40 && b < 40) colors.add('seal');
        if (r > 220 && g < 40 && b > 220) colors.add('bleed');
        if (b > 220 && r < 40 && g < 40) colors.add(i / 4 < width * height / 2 ? 'top' : 'bottom');
      }
      return { aspect: width / height, colors: [...colors].sort() };
    });
    await expect.poll(() => marks('imposed-side-1')).toMatchObject({ colors: ['art', 'seal', 'top'] });
    await id('view-mode-spread').click();
    const check = (number: number, aspect: number, colors: string[]) =>
      expect.poll(() => marks(`spread-page-${number}`)).toEqual({ aspect: expect.closeTo(aspect, 2), colors });
    // Both inherited boxes constrain the page. The turn puts the blue mark at the top.
    await check(1, 3 / 2, ['art', 'seal', 'top']);
    await id('btn-next-spread').click();
    await check(2, 3 / 2, ['art', 'top']);
    await check(3, 2 / 3, ['bottom']);
    await id('btn-next-spread').click();
    await check(4, 3 / 2, ['top']);

    // The Shelf must preserve the original PDF through a project save and reopen.
    await id('ribbon-tab-file').click();
    await id('ribbon-save').click();
    await expect(id('toast-stack')).toContainText(/Saved in this browser|Saved .+ to the Local Bookshelf/);
    await id('ribbon-close-book').click();
    await page.locator('[data-testid^="welcome-shelf-open-"]', { hasText: 'Page tree' }).click();
    await expect(id('imposed-sheet-stage')).toBeVisible();
    const download = page.waitForEvent('download');
    await (await chooseExport(page, 'quire')).click();
    const entries = extractZipEntries(await readDownloadBuffer(await download));
    expect(entries.find((entry) => entry.name === 'source.pdf')?.data).toEqual(source);
  });

  test('PDF spreads resolve stream and array references in order, including repeats', async ({ page }) => {
    await page.goto('/studio');
    await importPdfFromWelcome(page, 'marks.pdf', buildContentReferencesPdf(), 'Repeated marks');
    await page.getByTestId('view-mode-spread').click();
    const red = [255, 0, 0, 255], blue = [0, 0, 255, 255], blank = [255, 255, 255, 255];
    const check = (number: number, colors: number[][]) =>
      expect.poll(() => page.getByTestId(`spread-page-${number}`).locator('canvas').first().evaluate((canvas) => {
        const ctx = canvas.getContext('2d')!;
        return [1, 3, 5].map((x) => [...ctx.getImageData(canvas.width * x / 6, canvas.height / 2, 1, 1).data]);
      })).toEqual(colors);
    await check(1, [red, blank, blank]);
    await page.getByTestId('btn-next-spread').click();
    await check(2, [red, blue, red]);
    await check(3, [red, blue, red]);
    await page.getByTestId('btn-next-spread').click();
    await check(4, [blue, red, red]);
  });

  test('both PDF proofs paint Japanese text, math and dingbats in black', async ({ page }) => {
    await page.goto('/studio');
    await importPdfFromWelcome(page, 'fonts.pdf', buildFontProofPdf(), 'Font proof');
    for (const stage of ['imposed-sheet-stage', 'spread-stage']) {
      if (stage === 'spread-stage') await page.getByTestId('view-mode-spread').click();
      await expectFontProof(page, stage);
    }
  });

  for (const [stage, resource] of [
    ['imposed-sheet-stage', /\/assets\/pdf-cmap-[^/]+\.js$/],
    ['spread-stage', /\/assets\/Foxit[^/]+\.pfb$/],
  ] as const) {
    test(`reconnect repaints missing resources in place on ${stage}`, async ({ page, context, runtimeErrors }) => {
      // Going offline can also catch a request to the engine on its way.
      runtimeErrors.allow(/net::ERR_INTERNET_DISCONNECTED \(\S+\/(?:mcp\)|assets\/(?:pdf-cmap-|Foxit))/);
      await page.route(resource, (route) => route.abort('internetdisconnected'));
      await page.goto('/studio');
      await importPdfFromWelcome(page, 'fonts.pdf', buildFontProofPdf(), 'Font proof');
      const notice = page.getByTestId('pdf-preview-resource-warning');
      await expect(notice).toBeVisible();
      if (stage === 'spread-stage') {
        await page.getByTestId('view-mode-spread').click();
        await expect(page.getByTestId(stage)).toBeVisible();
        await expect(notice).toBeVisible();
      }
      const zoom = page.getByTestId('btn-zoom-in');
      await zoom.click();
      await zoom.focus();
      await context.setOffline(true);
      await page.unroute(resource);
      await context.setOffline(false);
      await expectFontProof(page, stage);
      await expect(page.getByTestId('btn-zoom-fit')).toHaveAttribute('aria-pressed', 'false');
      await expect(zoom).toBeFocused();
    });
  }

  test('Welcome holds Open File while importing the first choice', async ({ page }) => {
    await page.goto('/studio');
    const open = page.getByTestId('welcome-import-file');
    const [picker] = await Promise.all([page.waitForEvent('filechooser'), open.click()]);
    await whilePending(page, 'import', () => picker.setFiles({
      name: 'book.md', mimeType: 'text/markdown', buffer: Buffer.from('# Arrival\n\nFirst leaf.'),
    }), async () => {
      await expect(open).toBeDisabled();
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
  });

  test('Open and Append wait for the initial preview but stay available on a chapter change', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const open = id('ribbon-open-file');
    const input = id('command-palette-input');
    const append = id('palette-item-append-manuscript');
    const search = async () => {
      await page.keyboard.press('Control+k');
      await input.fill('manuscript');
      await expect(append).toHaveAttribute('aria-selected', 'true');
      await expect(id('palette-item-export')).toBeEnabled();
    };
    await page.goto('/studio');
    await expect(id('welcome-import-file')).toBeVisible();
    await whilePending(page, 'preview', () => id('input-import-file').setInputFiles({
      name: 'book.epub', mimeType: 'application/epub+zip', buffer: SAMPLE_EPUB,
    }), async () => {
      await id('ribbon-tab-file').click();
      await expect(open).toBeDisabled();
      await search();
      await expect(append).toBeDisabled();
      await page.keyboard.down('Enter');
      await expect(input).toBeFocused();
    });
    await expect(append).toBeEnabled();
    await page.keyboard.down('Enter');
    await page.keyboard.up('Enter');
    await expect(input).toBeFocused();
    await expect(append).toHaveAttribute('aria-selected', 'true');
    const [dismissed] = await Promise.all([page.waitForEvent('filechooser'), input.press('Enter')]);
    await dismissed.setFiles([]);
    await whilePending(page, 'preview', () => id('tree-node-2').click(), async () => {
      await expect(open).toBeEnabled();
      await search();
      await expect(append).toBeEnabled();
      const [picker] = await Promise.all([page.waitForEvent('filechooser'), append.click()]);
      await picker.setFiles({
        name: 'extra.md', mimeType: 'text/markdown', buffer: Buffer.from('# Addendum\n\nAnother leaf.'),
      });
    });
    await expect(id('left-pane')).toContainText('Addendum');
  });

  test('a late file picker leaves the active dialog intact and can retry the same files', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const choose = async () => {
      const picker = page.waitForEvent('filechooser');
      await id('welcome-import-file').click();
      return picker;
    };
    const files = ['First', 'Second'].map((name) => ({
      name: `${name}.md`, mimeType: 'text/markdown', buffer: Buffer.from(name),
    }));
    await page.goto('/studio');
    const held = await choose();
    await id('btn-settings').click();
    await expect(id('settings-dialog')).toBeVisible();
    await held.setFiles(files);
    await expect(id('toast-warn')).toContainText('choose the file again');
    await expect(id('combine-import-dialog')).toHaveCount(0);
    await expect(id('input-import-file')).toHaveValue('');
    await page.keyboard.press('Escape');
    await expect(id('settings-dialog')).toHaveCount(0);
    await (await choose()).setFiles(files);
    await expect(id('combine-import-dialog')).toBeVisible();
  });

  test('the same Open File picker handles a manuscript, PDF and saved book across layouts', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.goto('/studio');
    await expect(id('welcome-dropzone')).toBeVisible();
    const accept = await id('input-import-file').getAttribute('accept');
    await id('input-import-file').setInputFiles({
      name: 'book.epub', mimeType: 'application/epub+zip', buffer: SAMPLE_EPUB,
    });
    await expect(id('project-title')).toHaveText('Crossmode Test Book');
    const download = page.waitForEvent('download');
    await (await chooseExport(page, 'quire')).click();
    const archive = await readFile((await (await download).path())!);

    for (const { width, file, title } of [
      { width: 1024, file: { name: 'sample.pdf', mimeType: 'application/pdf', buffer: SAMPLE_PDF_16 }, title: 'The Typeset Monograph' },
      { width: 390, file: { name: 'book.quire', mimeType: 'application/octet-stream', buffer: archive }, title: 'Crossmode Test Book' },
    ]) {
      await page.setViewportSize({ width, height: 844 });
      if (!(await id('ribbon-open-file').isVisible())) await id('ribbon-tab-file').click();
      const event = page.waitForEvent('filechooser');
      await id('ribbon-open-file').click();
      const chooser = await event;
      expect(chooser.isMultiple()).toBe(true);
      expect(await chooser.element().getAttribute('accept')).toBe(accept);
      await chooser.setFiles(file);
      await expect(id('project-title')).toHaveText(title);
    }
  });

  test('imports PDF, gates EPUB-only tools, toggles RTL + Quarto with undo/redo, exports imposed PDF & .quire, and persists', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    const studio = page.locator('[data-quire-studio]');
    const expectedMode = testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm';
    await expect(studio).toHaveAttribute('data-quire-runtime', expectedMode);

    // 1. Import a 16-page A5 PDF from Welcome Dropzone
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'typeset-monograph.pdf',
      mimeType: 'application/pdf',
      buffer: SAMPLE_PDF_16,
    });

    await expect(page.getByTestId('project-title')).toHaveText('The Typeset Monograph');
    await expect(studio).toHaveAttribute('data-quire-source-kind', 'pdf');
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 30_000 });
    await expect(studio).toHaveAttribute('data-quire-pages', '16');
    await expect(studio).toHaveAttribute('data-quire-sheets', '4');

    // Lands straight on Imposed Sheets; the Status Bar carries the signature plan figures
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const telemetry = page.getByTestId('status-telemetry');
    await expect(telemetry).toHaveAttribute('data-quire-status-pages', '16');
    await expect(telemetry).toHaveAttribute('data-quire-status-sheets', '4');
    await expect(page.getByTestId('status-bar')).toContainText('4 sheets');

    // 2. Verify EPUB-only tabs, Text view mode, and Reading PDF export are gated cleanly
    await expect(page.getByTestId('ribbon-tab-manuscript')).toBeDisabled();
    await expect(page.getByTestId('ribbon-tab-manuscript')).toBeDisabled();
    await expect(page.getByTestId('ribbon-tab-design')).toBeDisabled();
    await expect(page.getByTestId('view-mode-edit')).toHaveCount(0);

    // Left sidebar shows PDF Source details & clickable signature jump list
    const sidebar = page.getByTestId('pdf-sidebar-info');
    await expect(sidebar).toBeVisible();
    await expect(sidebar).toContainText('16 pages');
    await expect(sidebar).toContainText('148 × 210 mm');
    await expect(page.getByTestId('pdf-sig-jump-1')).toBeVisible();

    // File > Export opens for a pre-typeset PDF with only its .quire file to choose
    await openTab(page, 'file');
    await page.getByTestId('ribbon-export').click();
    const exportDialog = page.getByTestId('export-manuscript-dialog');
    await expect(exportDialog.getByTestId('export-format-quire')).toHaveAttribute('aria-checked', 'true');
    await expect(exportDialog.getByTestId('export-format-reading_pdf')).toHaveAttribute('aria-disabled', 'true');
    await page.getByTestId('export-manuscript-close').click();
    await expect(exportDialog).toBeHidden();
    await openTab(page, 'print');
    // Impose Sheets reads as up to date only on the Sheets view it would show; from Spread it
    // still navigates there. A PDF keeps the Print tab on Spread, so both are on screen.
    const imposeSheets = page.getByTestId('ribbon-impose-view');
    await expect(imposeSheets).toHaveAttribute('data-q-tip', 'Up to date');
    await expect(imposeSheets).toBeDisabled();

    // 3. Spread view renders source PDF pages and double-click does NOT open Text editor
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('ribbon-tab-print')).toHaveAttribute('aria-selected', 'true');
    await expect(imposeSheets).toBeEnabled();
    await expect(page.getByTestId('ribbon-impose-download')).toBeEnabled();
    const spreadCanvas = page.getByTestId('spread-stage').locator('canvas').first();
    await expect(spreadCanvas).toBeVisible({ timeout: 20_000 });
    const box = await spreadCanvas.boundingBox();
    expect(box && box.width > 50 && box.height > 50).toBe(true);
    await spreadCanvas.dblclick();
    await expect(page.getByTestId('spread-stage')).toBeVisible();
    await expect(page.getByTestId('text-edit-view')).toHaveCount(0);

    // 4. Binding direction toggle (LTR -> RTL) inside Page & Paper flips spread & sheets
    await page.getByTestId('ribbon-impose-page-paper').click();
    const pagePaper = page.getByTestId('page-paper-dialog');
    await expect(pagePaper).toBeVisible();
    // A PDF keeps its own page: no page size, text direction or margins, and its sheet alone.
    for (const id of ['select-trim-preset-dialog', 'select-text-direction', 'options-section-margins', 'page-paper-preview-pages']) {
      await expect(pagePaper.getByTestId(id)).toHaveCount(0);
    }
    await page.getByTestId('select-page-direction').click();
    await page.getByRole('option', { name: /Right-bound/i }).click();
    await page.getByTestId('page-paper-close').click();
    await expect(pagePaper).toBeHidden();

    await expect(studio).toHaveAttribute('data-quire-page-direction', 'rtl');
    await expect(page.getByTestId('spread-toolbar')).toHaveAttribute(
      'data-quire-spread-left-page',
      '1',
    );
    await expect(page.getByTestId('spread-toolbar')).toHaveAttribute(
      'data-quire-spread-right-page',
      '',
    );

    // 5. Switch to Sheets, change to Quarto (2 sheets), and verify Undo/Redo
    await page.getByTestId('view-mode-imposed').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
    const formatSelect = page.getByTestId('select-impose-format');
    await formatSelect.click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await expect(formatSelect).toContainText('Quarto');
    await expect(studio).toHaveAttribute('data-quire-sheets', '2');
    await expect(telemetry).toHaveAttribute('data-quire-status-sheets', '2');

    await page.getByTestId('btn-undo').click();
    await expect(studio).toHaveAttribute('data-quire-sheets', '4');
    await expect(formatSelect).not.toContainText('Quarto');
    await expect(telemetry).toHaveAttribute('data-quire-status-sheets', '4');

    await page.getByTestId('btn-redo').click();
    await expect(studio).toHaveAttribute('data-quire-sheets', '2');
    await expect(formatSelect).toContainText('Quarto');

    // 6. Command Palette hides EPUB-only commands while exposing Binding direction & Impose actions
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await expect(page.getByTestId('palette-item-trim')).toHaveCount(0);
    for (const id of ['font', 'font-size', 'leading', 'indent', 'justify', 'hyphenate', 'scene-break', 'drop-cap']) {
      await expect(page.getByTestId(`palette-item-${id}`)).toHaveCount(0);
    }
    await expect(page.getByTestId('palette-item-direction')).toBeVisible();
    await expect(page.getByTestId('palette-item-impose-format')).toBeVisible();
    const search = page.getByTestId('command-palette-input');
    await search.fill('rotate source');
    await expect(page.getByTestId('palette-item-source-rotation')).toHaveAttribute('aria-selected', 'true');
    await search.press('Enter');
    await expect(page.getByTestId('select-source-rotation')).toBeFocused();
    // A PDF has only the Sheet view, so the preview shows no view switch.
    await expect(page.getByTestId('page-paper-preview')).toHaveAttribute('data-view', 'sheet');
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('page-paper-dialog')).toBeHidden();

    // 7. Download Imposed Sheets PDF through its check
    const imposedDlPromise = page.waitForEvent('download');
    await page.getByTestId('ribbon-impose-download').click();
    await expect(page.getByRole('dialog', { name: 'Check before you print' })).toBeVisible();
    await confirmPrintCheck(page);
    const imposedDl = await imposedDlPromise;
    expect(imposedDl.suggestedFilename()).toMatch(/\.pdf$/);
    const imposedBytes = await readFile((await imposedDl.path())!);
    expect(imposedBytes.subarray(0, 5).toString('ascii')).toBe('%PDF-');

    // 8. Export portable .quire archive, reload, and re-open it preserving PDF state, Quarto & RTL
    const archiveDlPromise = page.waitForEvent('download');
    await (await chooseExport(page, 'quire')).click();
    const archiveDl = await archiveDlPromise;
    expect(archiveDl.suggestedFilename()).toMatch(/\.quire$/);
    const archiveBytes = await readFile((await archiveDl.path())!);
    expect(archiveBytes.byteLength).toBeGreaterThan(200);

    // Runtime-specific persistence check before archive reload
    if (expectedMode === 'local_native') {
      await page.getByTestId('ribbon-open-bookshelf').click();
      await expect(page.getByTestId('bookshelf-dialog')).toBeVisible();
      await page.getByTestId('bookshelf-label-input').fill('pdf-e2e');
      await page.getByTestId('bookshelf-save-btn').click();
      const firstEntry = page.locator('[data-testid^="bookshelf-entry-"]').first();
      await expect(firstEntry).toBeVisible();
      await expect(firstEntry).toContainText('PDF');
      await expect(firstEntry).toContainText('16 pp');
      await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
    }

    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'typeset-monograph.quire',
      mimeType: 'application/octet-stream',
      buffer: archiveBytes,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Typeset Monograph');
    await expect(studio).toHaveAttribute('data-quire-source-kind', 'pdf');
    await expect(studio).toHaveAttribute('data-quire-page-direction', 'rtl');
    await expect(studio).toHaveAttribute('data-quire-sheets', '2');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
  });

  test('rejects invalid PDF cleanly and routes oversized PDF scale warning to Page & Paper', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // 1. Corrupt/non-PDF file produces friendly error toast
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'not-really.pdf',
      mimeType: 'application/pdf',
      buffer: Buffer.from('plain text masquerading as pdf', 'utf8'),
    });
    await expect(page.getByTestId('toast-danger')).toContainText(/not a valid PDF/i);

    // 2. Oversized PDF (220×290 mm onto A4 landscape Folio) displays scale warning that opens Page & Paper
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'oversize-plate.pdf',
      mimeType: 'application/pdf',
      buffer: OVERSIZE_PDF,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Oversize Folio Plate');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const warnBanner = page.getByTestId('imposed-warnings-banner');
    await expect(warnBanner).toBeVisible();
    // Cell dimensions (mm) stay intact in the scale banner.
    await expect(warnBanner).toContainText(/148\.5×210\.0 mm/);
    // Craft Inspector offers the print settings that fit an oversize PDF page.
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(
      page.getByTestId('craft-inspector').getByRole('button', { name: 'Page scaling', exact: true }).first(),
    ).toBeVisible();
    await page.getByTestId('status-inspector-toggle').click();

    await warnBanner.getByRole('button', { name: 'Page & Paper' }).click();
    await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
    await expect(page.getByTestId('select-scaling-mode')).toBeFocused();
  });

  test('preserves non-ASCII PDF filenames, maps page_range in sidebar, closes EPUB modals on switch, and formats diagnostic report', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    const studio = page.locator('[data-quire-studio]');

    // 1. Open EPUB, open Book Options dialog, then import PDF -> modal closes and stays closed on next EPUB
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'crossmode.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Crossmode Test Book');
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();

    // Drop a title-less PDF with non-ASCII UTF-8 filename over open Book Options modal.
    const pdfB64 = NO_TITLE_PDF_32.toString('base64');
    await page.evaluate((b64) => {
      const raw = atob(b64);
      const bytes = new Uint8Array(raw.length);
      for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], '日本語 — العربية.pdf', { type: 'application/pdf' }));
      window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, cancelable: true }));
    }, pdfB64);

    await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();
    await expect(page.getByTestId('project-title')).toHaveText('日本語 — العربية');
    await expect(studio).toHaveAttribute('data-quire-source-kind', 'pdf');

    // Disabled ribbon tabs show not-allowed cursor.
    const disabledCursor = await page
      .getByTestId('ribbon-tab-design')
      .evaluate((el) => getComputedStyle(el).cursor);
    expect(disabledCursor).toBe('not-allowed');

    // Reject repeated open ranges that overflow the selection budget. The corrected
    // signed bounds must use the engine's source order in the sidebar and spread.
    await page.getByTestId('ribbon-signatures-map').click();
    const range = page.getByTestId('input-page-range');
    await range.fill('1-,'.repeat(400) + '1-');
    await range.press('Enter');
    await expect(page.getByTestId('page-range-error')).toContainText('limit');
    await range.fill('+17-+32');
    await range.press('Enter');
    await expect(page.getByTestId('page-range-error')).toHaveCount(0);
    await page.getByTestId('signatures-close').click();
    await expect(page.getByTestId('signatures-dialog')).toBeHidden();
    await expect(page.getByTestId('pdf-sig-jump-1')).toContainText('pp. 17–32');
    await page.getByTestId('view-mode-spread').click();
    await page.getByTestId('pdf-sig-jump-1').click();
    await expect(page.getByTestId('spread-indicator')).toContainText('17');

    // Diagnostic report prints PDF page/size info instead of "0 chapters · 0 words".
    await page.getByTestId('btn-settings').click();
    await openOptionsSection(page, 'help', 'settings-dialog');
    const reportDl = page.waitForEvent('download');
    await page.getByTestId('settings-save-report').click();
    const reportText = await readFile((await (await reportDl).path())!, 'utf8');
    expect(reportText).toContain('(PDF) · 32 pages');
    expect(reportText).not.toContain('0 chapters · 0 words');
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // Browser Storage keeps the edited page range. Local Native asks before replacing it.
    await openTab(page, 'file');
    const choose = page.waitForEvent('filechooser');
    await page.getByTestId('ribbon-open-file').click();
    await (await choose).setFiles({
      name: 'crossmode.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    if (testInfo.project.name === 'local-native') {
      await expect(page.getByTestId('replace-book-confirm')).toBeVisible();
      await page.getByTestId('confirm-replace-book').click();
    }
    await expect(page.getByTestId('project-title')).toHaveText('Crossmode Test Book');
    await expect(studio).toHaveAttribute('data-quire-source-kind', 'epub');
    await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();
    await expect(page.getByTestId('ribbon-tab-design')).toBeEnabled();
  });

  test('a retyped range shares its pending reply while a changed range gets its own', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await page.goto('/studio');
    await importPdfFromWelcome(page, 'book.pdf', SAMPLE_PDF_16, 'The Typeset Monograph');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await id('ribbon-signatures-map').click();
    const input = id('input-page-range');
    const replies = await withImpositionReplies(page, async (hold) => {
      const retype = (range: string, next = range) => hold(async () => {
        await input.fill(range);
        await input.press('Enter');
      }, async ({ patch }) => {
        expect(patch.page_range).toBe(range);
        await input.fill('1-');
        await input.fill(next);
        await input.press('Enter');
        await input.press('Enter');
      });
      await retype('1-21');
      await expect(id('page-range-error')).toContainText('exceeds');
      await retype('7-8');
      await expect(id('signatures-warnings')).toContainText('2 of 16');
      await expect(id('signatures-warnings')).not.toContainText('estimates until the book is typeset');
      await expect(id('page-range-error')).toHaveCount(0);
      await retype('1-4', '7-8');
      await id('signatures-close').click();
      await expect(id('signatures-dialog')).toBeHidden();
      await expect(id('pdf-sig-jump-1')).toContainText('7–8');
    });
    expect(replies.map(({ patch }) => patch.page_range)).toEqual(['1-21', '7-8', '1-4', '7-8']);
    expect(replies.map(({ ok }) => ok)).toEqual([false, true, true, true]);
  });

  test('Page & Paper offers source rotation for a PDF only', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // EPUB pages are typeset upright: there is no source to turn, but there is a page size.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'crossmode.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Crossmode Test Book');
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-page-paper').click();
    const epubDialog = page.getByTestId('page-paper-dialog');
    await expect(epubDialog).toBeVisible();
    await expect(epubDialog.getByTestId('select-trim-preset-dialog')).toBeVisible();
    await expect(epubDialog.getByTestId('select-source-rotation')).toHaveCount(0);
  });

  test('turning a landscape PDF 90° from the scale-down banner prints it 1:1', async ({ page }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // A landscape PDF on portrait cells: one banner, in the Sheets view, offers the turn.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'landscape.pdf',
      mimeType: 'application/pdf',
      buffer: LANDSCAPE_PDF,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Landscape Calendar');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const warnBanner = page.getByTestId('imposed-warnings-banner');
    await expect(warnBanner).toBeVisible();
    await expect(warnBanner).toContainText(/70\.7%/);
    await expect(warnBanner).toContainText('Turned 90°, pages print at 100%.');
    await expect(page.getByTestId('source-turn-guidance')).toHaveCount(0);

    await page.getByTestId('ribbon-impose-page-paper').click();
    const pdfDialog = page.getByTestId('page-paper-dialog');
    await expect(pdfDialog.getByTestId('select-source-rotation')).toBeEnabled();
    await expect(pdfDialog.getByTestId('select-source-rotation')).toContainText('None');
    await page.keyboard.press('Escape');
    await expect(pdfDialog).toBeHidden();

    await warnBanner.getByTestId('btn-rotate-source-pages').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await expect(warnBanner).toBeHidden({ timeout: 30_000 });
    await expect(page.getByTestId('source-turn-guidance')).toHaveCount(0);
    await page.getByTestId('ribbon-impose-page-paper').click();
    await expect(
      page.getByTestId('page-paper-dialog').getByTestId('select-source-rotation'),
    ).toContainText('90° clockwise');
  });
});

test('phone warning links step across list pages and return to the last viewed warning', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const pages = 64;
  const pdf = buildSamplePdf({
    title: 'Stamp proofs',
    pages,
    missingStampPages: Array.from({ length: pages }, (_, index) => index + 1),
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/studio');
  await importPdfFromWelcome(page, 'stamps.pdf', pdf, 'Stamp proofs');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('status-inspector-toggle').click();
  await id('inspector-warnings-show-more').click();
  const links = id('inspector-warning-page');
  await expect(links).toHaveCount(pages);
  const targets = (await links.allInnerTexts()).map((text) => Number(text.match(/\d+/)?.[0]));
  await links.last().click();
  await expect(id(`spread-page-${targets.at(-1)}`)).toBeVisible();
  await id('phone-return-next').click();
  await expect(id(`spread-page-${targets[0]}`)).toBeVisible();
  await id('phone-return-prev').click();
  await id('phone-return-prev').click();
  await expect(id(`spread-page-${targets.at(-2)}`)).toBeVisible();
  await id('phone-return-back').click();
  const viewed = links.nth(pages - 2);
  await expect(viewed).toBeInViewport({ ratio: 1 });
  await expect(viewed).toBeFocused();
  await viewed.click({ trial: true });
});

test('repaired PDF pages link to the source and only affect downloads that include them', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const title = 'Repaired proofs';
  const pdf = buildSamplePdf({ title, pages: 32, damagedContentPages: [18] });
  await page.goto('/studio');
  await importPdfFromWelcome(page, 'damaged.pdf', pdf, title);
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await markPrinterChecked(page);
  await id('status-open-signatures-map').click();
  await showSignaturesView(page, 'map');
  const [clean] = await Promise.all([page.waitForEvent('download'), id('sig-dialog-download-1').click()]);
  expect((await readDownloadBuffer(clean)).subarray(0, 5).toString()).toBe('%PDF-');
  await id('sig-dialog-download-2').click();
  const warning = 'Source PDF page 18 has missing or invalid content';
  await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
  await id('preflight-inspect').click();
  const panel = id('craft-inspector-body');
  await expect(panel).toContainText(warning);
  await panel.getByTestId('inspector-warning-page').click();
  await expect(id('spread-page-18')).toBeVisible();
  await id('btn-open-test-print').click();
  await id('test-print-pick-p18').click();
  for (const kind of ['single', 'sheet']) {
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      id(`btn-test-print-${kind}`).click(),
    ]);
    await expect(id('test-print-warnings')).toContainText(download.suggestedFilename());
    await expect(id('test-print-warnings')).toContainText(warning);
  }
});
