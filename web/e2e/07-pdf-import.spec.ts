import { readFile } from 'node:fs/promises';
import { expect, test } from '@playwright/test';
import { buildSamplePdf } from './fixtures';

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

test.describe('Direct PDF Import & Imposition Workflow (Dual Runtime)', () => {
  test('imports PDF, gates EPUB-only tools, toggles RTL + Quarto with undo/redo, exports imposed PDF & .quire, and persists', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    const studio = page.locator('[data-quire-studio]');
    const expectedMode = testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm';
    await expect(studio).toHaveAttribute('data-quire-runtime', expectedMode);

    // 1. Import a 16-page A5 PDF from Welcome Dropzone
    await page.getByTestId('input-import-pdf').setInputFiles({
      name: 'typeset-monograph.pdf',
      mimeType: 'application/pdf',
      buffer: SAMPLE_PDF_16,
    });

    await expect(page.getByTestId('project-title')).toHaveText('The Typeset Monograph');
    await expect(studio).toHaveAttribute('data-quire-source-kind', 'pdf');
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 30_000 });
    await expect(studio).toHaveAttribute('data-quire-pages', '16');
    await expect(studio).toHaveAttribute('data-quire-sheets', '4');

    // Lands straight on Imposed Sheets with signature plan rendered
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('signature-plan-strip')).toContainText('Text (16)');
    await expect(page.getByTestId('signature-plan-strip')).toContainText('4 sheets');

    // 2. Verify EPUB-only tabs, Text view mode, and Reading PDF export are gated cleanly
    await expect(page.getByTestId('ribbon-tab-structure')).toBeDisabled();
    await expect(page.getByTestId('ribbon-tab-edit')).toBeDisabled();
    await expect(page.getByTestId('ribbon-tab-typeset')).toBeDisabled();
    await expect(page.getByTestId('view-mode-edit')).toHaveCount(0);

    // Left sidebar shows PDF Source details & clickable signature jump list
    const sidebar = page.getByTestId('pdf-sidebar-info');
    await expect(sidebar).toBeVisible();
    await expect(sidebar).toContainText('16 pages');
    await expect(sidebar).toContainText('148 × 210 mm');
    await expect(page.getByTestId('pdf-sig-jump-1')).toBeVisible();

    // File tab disables Reading PDF export for pre-typeset PDFs
    await page.getByTestId('ribbon-tab-file').click();
    await expect(page.getByTestId('ribbon-export-reading-pdf')).toBeDisabled();
    await page.getByTestId('ribbon-tab-impose').click();

    // 3. Spread view renders source PDF pages and double-click does NOT open Text editor
    await page.getByTestId('view-mode-spread').click();
    const spreadCanvas = page.getByTestId('spread-stage').locator('canvas').first();
    await expect(spreadCanvas).toBeVisible({ timeout: 20_000 });
    const box = await spreadCanvas.boundingBox();
    expect(box && box.width > 50 && box.height > 50).toBe(true);
    await spreadCanvas.dblclick();
    await expect(page.getByTestId('spread-stage')).toBeVisible();
    await expect(page.getByTestId('text-edit-view')).toHaveCount(0);

    // 4. Binding direction toggle (LTR -> RTL) inside Impose Options flips spread & sheets
    await page.getByTestId('ribbon-impose-options').click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
    await page.getByTestId('select-impose-page-direction').click();
    await page.getByRole('option', { name: /Right-bound/i }).click();
    await page.getByTestId('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('impose-options-dialog')).toBeHidden();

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
    await page.getByTestId('ribbon-impose-options').click();
    await page.getByTestId('impose-opt-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await page.getByTestId('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('signature-plan-strip')).toContainText('Quarto · 8 pp/sh');
    await expect(studio).toHaveAttribute('data-quire-sheets', '2');

    await page.getByTestId('btn-undo').click();
    await expect(studio).toHaveAttribute('data-quire-sheets', '4');
    await expect(page.getByTestId('signature-plan-strip')).not.toContainText('Quarto · 8 pp/sh');
    await expect(page.getByTestId('signature-plan-strip')).toContainText('4 sheets');

    await page.getByTestId('btn-redo').click();
    await expect(studio).toHaveAttribute('data-quire-sheets', '2');
    await expect(page.getByTestId('signature-plan-strip')).toContainText('Quarto · 8 pp/sh');

    // 6. Command Palette hides EPUB-only commands while exposing Binding direction & Impose actions
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await expect(page.getByTestId('palette-item-trim')).toHaveCount(0);
    await expect(page.getByTestId('palette-item-font')).toHaveCount(0);
    await expect(page.getByTestId('palette-item-direction')).toBeVisible();
    await expect(page.getByTestId('palette-item-impose-format')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('command-palette')).toBeHidden();

    // 7. Download Imposed Sheets PDF (A5 on Quarto triggers scale preflight warning -> confirm Download Anyway)
    await page.getByTestId('ribbon-impose-download').click();
    const preflightDialog = page.getByRole('dialog', { name: /Craft Warnings Before Export/i });
    await expect(preflightDialog).toBeVisible();
    const imposedDlPromise = page.waitForEvent('download');
    await preflightDialog.getByRole('button', { name: /Download Anyway/i }).click();
    const imposedDl = await imposedDlPromise;
    expect(imposedDl.suggestedFilename()).toMatch(/\.pdf$/);
    const imposedBytes = await readFile((await imposedDl.path())!);
    expect(imposedBytes.subarray(0, 5).toString('ascii')).toBe('%PDF-');

    // 8. Export portable .quire archive, reload, and re-open it preserving PDF state, Quarto & RTL
    await page.getByTestId('ribbon-tab-file').click();
    const archiveDlPromise = page.waitForEvent('download');
    await page.getByTestId('ribbon-export-archive').click();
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
    await page.getByTestId('input-open-archive').setInputFiles({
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

  test('rejects invalid PDF cleanly and routes oversized PDF scale warning to Impose Options', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // 1. Corrupt/non-PDF file produces friendly error toast
    await page.getByTestId('input-import-pdf').setInputFiles({
      name: 'not-really.pdf',
      mimeType: 'application/pdf',
      buffer: Buffer.from('plain text masquerading as pdf', 'utf8'),
    });
    await expect(page.getByTestId('toast-danger')).toContainText(/not a valid PDF/i);

    // 2. Oversized PDF (220×290 mm onto A4 landscape Folio) displays scale warning that opens Impose Options
    await page.getByTestId('input-import-pdf').setInputFiles({
      name: 'oversize-plate.pdf',
      mimeType: 'application/pdf',
      buffer: OVERSIZE_PDF,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Oversize Folio Plate');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const warnBanner = page.getByTestId('imposed-warnings-banner');
    await expect(warnBanner).toBeVisible();
    await warnBanner.getByRole('button', { name: /Impose Options/i }).click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
  });
});
