import { expect, test } from './test';
import { buildSamplePdf, loadGrandChronicleEpub } from './fixtures';
import {
  expectValidPdfBuffer,
  expectValidSignaturesZip,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openStudio,
  readDownloadBuffer,
} from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();
const BIG_PDF_160 = buildSamplePdf({
  pages: 160,
  widthMm: 148,
  heightMm: 210,
  title: 'Ten Signature Compendium',
});

test.describe('Pass 3 — Bindery Marks, Test Print, Signatures Map Dialog & Batch ZIP', () => {
  test('fold marks default OFF, mark appearance styles update options, and Test Print works from Quick Preview (trim + imposed sheet)', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Select Chapter 1 and wait for its multi-window preview before stepping to Window 2 (Pages 6–7)
    const ch1Node = page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 1:/ }).first();
    await ch1Node.click();
    await expect(page.getByTestId('pill-preview-next-window')).toBeVisible({ timeout: 25_000 });
    await page.getByTestId('pill-preview-next-window').click();
    await expect(page.getByTestId('spread-indicator')).toContainText(/Pages 6–7 of/i, {
      timeout: 20_000,
    });

    // 1. Test Print (Single trim page) directly from Quick Preview — choose p. 7 from the 2-page spread picker
    await page.getByTestId('btn-open-test-print').click();
    await expect(page.getByTestId('test-print-dialog')).toBeVisible();
    await expect(page.getByTestId('test-print-page-picker')).toBeVisible();
    await page.getByTestId('test-print-pick-p7').click();
    const [singleDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('btn-test-print-single').click(),
    ]);
    expect(singleDl.suggestedFilename()).toMatch(/-test-page-p7\.pdf$/);
    expectValidPdfBuffer(await readDownloadBuffer(singleDl), 1000);

    // 2. Test Print (1-sheet imposed 1:1 test) directly from Quick Preview (switch picker to p. 6)
    await page.getByTestId('btn-open-test-print').click();
    await expect(page.getByTestId('test-print-dialog')).toBeVisible();
    await page.getByTestId('test-print-pick-p6').click();
    const [sheetDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('btn-test-print-sheet').click(),
    ]);
    expect(sheetDl.suggestedFilename()).toMatch(/-test-sheet-p6\.pdf$/);
    expectValidPdfBuffer(await readDownloadBuffer(sheetDl), 1000);

    // 3. Impose tab: Fold marks default OFF; schematic only draws printed fold ticks when enabled
    await page.getByTestId('ribbon-tab-impose').click();
    await expect(page.getByTestId('switch-fold-marks')).toHaveAttribute('aria-checked', 'false');
    await page.getByTestId('ribbon-impose-options').click();
    const impDialog = page.getByTestId('impose-options-dialog');
    await expect(impDialog).toBeVisible();

    await page.getByTestId('select-mark-tone').click();
    await page.getByRole('option', { name: /Light gray/i }).click();
    await page.getByTestId('select-mark-line-style').click();
    await page.getByRole('option', { name: /Dashed/i }).click();
    // With Fold Marks & Spine Bounds both OFF, changing tone/style MUST NOT draw phantom printed fold ticks
    await expect(page.getByTestId('schematic-printed-fold-marks')).toHaveCount(0);

    await page.getByTestId('select-sewing-mode').click();
    await page.getByRole('option', { name: /Outside spine/i }).click();
    await expect(page.getByTestId('select-sewing-style')).toBeVisible();
    await page.getByTestId('select-sewing-style').click();
    await page.getByRole('option', { name: /Micro-dot/i }).click();

    // Live schematic preview renders SVG with updated marks; Reset Defaults clears unapplied drafts
    // without colliding keys or duplicating either draft field.
    await expect(page.getByTestId('impose-options-preview').locator('svg').first()).toBeVisible();
    await page.getByTestId('input-custom-signatures').fill('999-bad');
    await page.getByTestId('input-page-range').fill('999-bad');
    await page.getByTestId('impose-options-reset').click();
    await expect(impDialog.getByTestId('dialog-dirty-guard')).toBeVisible();
    await impDialog.getByTestId('dialog-dirty-discard').click();
    await expect(page.getByTestId('input-custom-signatures')).toHaveCount(1);
    await expect(page.getByTestId('input-page-range')).toHaveCount(1);
    await expect(page.getByTestId('input-custom-signatures')).toHaveValue('');
    await expect(page.getByTestId('input-page-range')).toHaveValue('');
    await impDialog.getByRole('button', { name: 'Close' }).click();
  });

  test('large multi-signature book (10 sigs) uses Signatures Map Dialog, jumps cleanly, downloads individual PDF & full verified .zip', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importPdfFromWelcome(
      page,
      'ten-signatures.pdf',
      BIG_PDF_160,
      'Ten Signature Compendium',
    );

    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });

    // The Sheets view carries no signature strip; the Status Bar "N sigs" opens the XL Signatures Map
    await expect(page.getByTestId('imposed-toolbar')).toBeVisible();
    await expect(page.getByTestId('status-open-signatures-map')).toContainText('10 sigs');
    await page.getByTestId('status-open-signatures-map').click();

    const sigDialog = page.getByTestId('signatures-dialog');
    await expect(sigDialog).toBeVisible();
    await expect(page.getByTestId('sig-dialog-row-1')).toBeVisible();
    await expect(page.getByTestId('sig-dialog-row-10')).toBeVisible();

    // Download a single signature PDF directly from the dialog
    const [singleSigDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('sig-dialog-download-7').click(),
    ]);
    expect(singleSigDl.suggestedFilename()).toMatch(/sig0?7|sig-0?7/i);
    expectValidPdfBuffer(await readDownloadBuffer(singleSigDl), 400);

    // Download All Signatures (.zip) and parse EVERY entry inside the ZIP to verify all 10 valid PDFs
    const [zipDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('btn-download-all-sigs-zip').click(),
    ]);
    expect(zipDl.suggestedFilename()).toMatch(/-signatures\.zip$/);
    const entries = expectValidSignaturesZip(await readDownloadBuffer(zipDl), 10);
    expect(entries[0].name).toMatch(/01/);
    expect(entries[9].name).toMatch(/10/);

    // Jump to Signature 7 closes dialog and lands on Sig 7 in sheet toolbar
    await page.getByTestId('sig-dialog-jump-7').click();
    await expect(sigDialog).toBeHidden();
    await expect(page.getByTestId('imposed-toolbar')).toContainText('Sig 7');

    // Page range (10-25) updates Signatures Map Dialog labels to reflect true source page numbers (pp. 10–25)
    await page.getByTestId('ribbon-impose-options').click();
    await page.getByTestId('input-page-range').fill('10-25');
    await page.getByTestId('btn-apply-page-range').click();
    await page.getByTestId('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(page.getByTestId('sig-dialog-legend')).toContainText('Text (16)', { timeout: 20_000 });
    await expect(page.getByTestId('sig-dialog-row-1')).toContainText(/10–25/);
    await page.getByTestId('signatures-dialog').getByRole('button', { name: 'Close' }).click();

    // Test Print also works cleanly from Spread view on a PDF-imported book
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 20_000 });
    await page.getByTestId('btn-open-test-print').click();
    await expect(page.getByTestId('test-print-dialog')).toBeVisible();
    const [pdfTestDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('btn-test-print-single').click(),
    ]);
    expectValidPdfBuffer(await readDownloadBuffer(pdfTestDl), 300);
  });

  test('Signatures and Duplex & Creep previews draw every nested bifolium of a quarto or octavo sheet', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importPdfFromWelcome(page, 'ten-signatures.pdf', BIG_PDF_160, 'Ten Signature Compendium');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await page.getByTestId('ribbon-tab-impose').click();

    const dialog = page.getByTestId('impose-options-dialog');
    // Fold lives on the ribbon, sheets per signature in Impose & Sewing Options.
    const setFormat = async (name: RegExp, sheetsPerSig: string) => {
      await page.getByTestId('select-impose-format').click();
      await page.getByRole('option', { name }).click();
      await expect(page.getByTestId('select-impose-format')).toContainText(name);
      await page.getByTestId('ribbon-impose-options').click();
      await expect(dialog).toBeVisible();
      const sheets = page.getByTestId('input-sheets-per-sig');
      await sheets.fill(sheetsPerSig);
      await sheets.press('Enter');
      await expect(sheets).toHaveValue(sheetsPerSig);
    };
    const gathering = page.getByTestId('impose-options-preview').locator('svg[data-drawn-bifolia]');
    const creep = page.getByTestId('impose-preview-creep');

    // Octavo, one sheet per signature: one printed sheet folds into 4 nested bifolia.
    await setFormat(/Octavo/, '1');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '4');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '1');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '4');
    await page.getByTestId('impose-preview-duplex').click();
    await expect(creep).toHaveAttribute('data-bifolia-per-sheet', '4');
    await expect(creep).toHaveAttribute('data-drawn-bifolia', '4');
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    // Quarto, two sheets per signature: 2 sheets x 2 bifolia.
    await setFormat(/Quarto/, '2');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '2');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '2');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '4');
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    // Sextodecimo (16-up), one sheet per signature: 1 sheet folds into 8 nested bifolia and offers per-leaf creep.
    await setFormat(/Sextodecimo/, '1');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '8');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '1');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '8');
    await page.getByTestId('impose-preview-duplex').click();
    await expect(creep).toHaveAttribute('data-bifolia-per-sheet', '8');
    await expect(creep).toHaveAttribute('data-drawn-bifolia', '8');
    await expect(page.getByTestId('creep-suggestion')).toBeVisible();
    await dialog.getByRole('button', { name: 'Close' }).click();
  });
});
