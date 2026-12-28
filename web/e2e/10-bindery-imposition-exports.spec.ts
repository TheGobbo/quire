import { readFileSync } from 'node:fs';
import { expect, type Locator, type Page, test } from './test';
import { buildLayeredPdf, buildSampleEpub, buildSamplePdf, loadGrandChronicleEpub } from './fixtures';
import {
  chooseExport,
  closeTutorialGuide,
  confirmPrintCheck,
  dismissVisibleNotices,
  expectBackLayerReleased,
  expectValidPdfBuffer,
  expectValidSignaturesZip,
  importEpubFromWelcome,
  importPdfFromWelcome,
  markPrinterChecked,
  openImposeOptions,
  openOptionsSection,
  openPagePaper,
  openSignatures,
  openStudio,
  openTab,
  readDownloadBuffer,
  ribbonControl,
  showSignaturesView,
  startTutorialFromWelcome,
} from './helpers';
import { withImpositionReplies } from './impositionReplies';

const GRAND_CHRONICLE = loadGrandChronicleEpub();
const BIG_PDF_160 = buildSamplePdf({
  pages: 160,
  widthMm: 148,
  heightMm: 210,
  title: 'Ten Signature Compendium',
});

async function expectProofAcrossLayouts(page: Page, source: 'spread' | 'preview-svg', selected: number) {
  const id = (name: string) => page.getByTestId(name);
  const dialog = id('test-print-dialog');
  const desktop = page.viewportSize()!;
  const choice = id(`test-print-pick-p${selected}`);
  await expect(choice).toBeChecked();
  // A short window can show a single page even before the workspace changes to phone sheets.
  for (const viewport of [{ width: 430, height: 410 }, { width: 390, height: 844 }]) {
    await page.setViewportSize(viewport);
    await expect(id('test-print-page-picker')).toBeHidden();
    await expect(dialog).toHaveAccessibleDescription(new RegExp(`Page ${selected}\\b`));
    await expect(id(`${source}-page-${selected}`)).toBeVisible();
  }
  await expect(id('btn-pill-more')).toBeVisible();
  await page.keyboard.press('Tab');
  await expect(dialog.locator(':focus')).toHaveCount(1);
  await page.setViewportSize(desktop);
  await expect(choice).toBeChecked();
}

test.describe('Bindery Marks, Test Print, Signatures Map Dialog & Batch ZIP', () => {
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

    // 1. Test Print (Single trim page) directly from Quick Preview: choose p. 7 from the 2-page spread picker
    await page.getByTestId('btn-open-test-print').click();
    await expect(page.getByTestId('test-print-dialog')).toBeVisible();
    await expect(page.getByTestId('test-print-page-picker')).toBeVisible();
    await page.getByTestId('test-print-pick-p7').click();
    const proof = page.getByTestId('test-print-dialog');
    await expect(proof).toHaveAccessibleDescription(/Chapter preview.*Page 7.*100%/);
    await expect(proof).toContainText('148.5 × 210 mm');
    await expect(proof).not.toContainText('Fit ·');
    await expect(proof).toContainText('297 × 210 mm');
    await expect(proof).toContainText('Flip on the long edge');
    await expect(proof).not.toContainText('fold and trim marks');
    await expectProofAcrossLayouts(page, 'preview-svg', 7);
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

    // 3. Impose Options: Fold marks default OFF; schematic only draws printed fold ticks when enabled
    const impDialog = await openImposeOptions(page, 'marks');
    await expect(page.getByTestId('switch-fold-marks-dialog')).toHaveAttribute('aria-checked', 'false');
    const ink = page.getByTestId('schematic-printed-ink');
    const block = ink.locator(':scope > div').first();
    await expect(block).toBeVisible();
    // The collation block must stand apart from the one-pixel non-printing fold guide.
    expect((await block.boundingBox())!.width).toBeGreaterThanOrEqual(5);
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
    const station = ink.locator('i > i').first();
    await expect(station).toHaveCSS('background-color', 'rgb(158, 158, 158)');
    await expect(block).toHaveCSS('background-color', 'rgb(158, 158, 158)');

    // Live schematic preview renders the figure with updated marks.
    await expect(page.getByTestId('impose-options-preview').locator('[data-tab]').first()).toBeVisible();
    await page.getByTestId('impose-options-close').click();
    await expect(impDialog).toBeHidden();

    // The Gatherings reset drops refused drafts at once, as Book Options does, without colliding
    // keys or duplicating either field.
    const sigDialog = await openSignatures(page, 'gatherings');
    const sigReset = page.getByTestId('signatures-reset');
    await expect(sigReset).toBeDisabled();
    await page.getByTestId('input-custom-signatures').fill('999-bad');
    await page.getByTestId('input-page-range').fill('999-bad');
    await expect(sigReset).toBeEnabled();
    await sigReset.click();
    await expect(sigDialog.getByTestId('dialog-dirty-guard')).toHaveCount(0);
    await expect(page.getByTestId('input-custom-signatures')).toHaveCount(1);
    await expect(page.getByTestId('input-page-range')).toHaveCount(1);
    await expect(page.getByTestId('input-custom-signatures')).toHaveValue('');
    await expect(page.getByTestId('input-page-range')).toHaveValue('');
    await expect(sigReset).toBeDisabled();
    await page.getByTestId('signatures-close').click();
    await expect(sigDialog).toBeHidden();

    // The marks kept their tone, line and sewing until the Marks reset puts them back.
    await openImposeOptions(page, 'marks');
    const reset = page.getByTestId('impose-options-reset');
    await expect(page.getByTestId('select-mark-tone')).toContainText(/Light gray/i);
    await expect(reset).toBeEnabled();
    await reset.click();
    await expect(page.getByTestId('select-mark-tone')).not.toContainText(/Light gray/i);
    await expect(page.getByTestId('select-sewing-mode')).not.toContainText(/Outside spine/i);
    await expect(reset).toBeDisabled();
    await impDialog.getByRole('button', { name: 'Close' }).click();
  });

  test('Test Print keeps proofs available and reports only the pages in each download', async ({ page }) => {
    // An unbroken filename must wrap without pushing warnings past the dialog edge.
    const title = 'M'.repeat(60);
    const pdf = buildSamplePdf({ pages: 8, title, missingStampPages: [2, 4, 6], staleFieldPage: 2 });
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await importPdfFromWelcome(page, 'stamps.pdf', pdf, title);
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await id('view-mode-spread').click();
    await id('btn-next-spread').click();
    await id('btn-open-test-print').click();
    await id('test-print-pick-p2').click();
    const report = id('test-print-warnings');
    const download = async (kind: 'single' | 'sheet') => {
      const [file] = await Promise.all([
        page.waitForEvent('download'),
        id(`btn-test-print-${kind}`).click(),
      ]);
      expectValidPdfBuffer(await readDownloadBuffer(file));
      return file.suggestedFilename();
    };

    // Page 4 shares the first sheet. Page 6 belongs to a different sheet.
    for (const kind of ['single', 'sheet'] as const) {
      const name = await download(kind);
      await expect(id('toast-warn').filter({ hasText: name })).toBeVisible();
      await expect(report).toContainText(name);
      await expect(report).toBeInViewport({ ratio: 1 });
      await expect(report).toContainText('Page 2 is missing 1 printable annotation');
      await expect(report).toContainText('Page 2 has 1 field that may print blank');
      await expect(report).not.toContainText(/(?:DRAFT|FINAL) VALUE/);
      await expect(report.getByRole('listitem')).toHaveCount(kind === 'single' ? 2 : 3);
      if (kind === 'sheet') await expect(report).toContainText('Page 4 is missing 1 printable annotation');
      await dismissVisibleNotices(page);
    }

    await id('test-print-pick-p3').click();
    await expect(report).toBeHidden();
    await expectProofAcrossLayouts(page, 'spread', 3);
    const clean = await download('single');
    expect(clean).toMatch(/-test-page-p3\.pdf$/);
    await expect(id('test-print-dialog')).toBeHidden();
    await expect(id('toast-ok').filter({ hasText: clean })).toBeVisible();
  });

  test('short phones keep each signature label with its reprint action when tabbing and reopening', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 320, height: 568 });
    await importPdfFromWelcome(page, 'map.pdf', buildSamplePdf({ pages: 49, title: 'Map' }), 'Map');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    const openMap = async () => {
      await page.keyboard.press('Control+k');
      await id('command-palette-input').fill('reprint');
      await id('palette-item-signatures-map').click();
      await expect(id('signatures-dialog')).toBeVisible();
      await showSignaturesView(page, 'map');
    };
    await openMap();
    await expect(id('sig-dialog-row-1')).toBeInViewport({ ratio: 1 });
    await id('sig-dialog-jump-1').press('Tab');
    await expect(id('sig-dialog-download-1')).toBeFocused();
    await expect(id('sig-dialog-row-1')).toBeInViewport({ ratio: 1 });
    await id('sig-dialog-jump-4').click();
    await expect(id('signatures-dialog')).toBeHidden();
    await expectBackLayerReleased(page);
    await openMap();
    await expect(id('sig-dialog-row-4')).toHaveAttribute('aria-current', 'true');
    await expect(id('sig-dialog-row-4')).toBeInViewport({ ratio: 1 });
  });

  test('the Test Print shortcut and reprint searches preserve the signature plan and its PDFs', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await importPdfFromWelcome(page, 'folio.pdf', buildSamplePdf({ pages: 56, title: 'Folio' }), 'Folio');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await markPrinterChecked(page);
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', '4, 3, 3, 4');
    await id('signatures-close').click();
    await id('view-mode-spread').click();
    await expect(id('spread-stage')).toBeVisible();

    const expectPlan = async () => {
      await expect(id('signatures-dialog')).toBeVisible();
      await showSignaturesView(page, 'map');
      await expect(page.getByRole('dialog')).toHaveCount(1);
      await expect(id('test-print-dialog')).toBeHidden();
      await expect(id('command-palette')).toBeHidden();
      await expect(page.getByTestId(/^sig-dialog-row-/)).toContainText(['1–16', '17–28', '29–40', '41–56']);
      for (const switchId of ['sig-dialog-balance-sigs', 'sig-dialog-uniform-sigs']) {
        await expect(id(switchId)).toBeDisabled();
        await expect(id(switchId)).not.toBeChecked();
      }
    };
    const closeMap = async () => {
      await page.keyboard.press('Escape');
      await expect(page.getByRole('dialog')).toHaveCount(0);
      await expect(id('spread-stage')).toBeVisible();
      await expectBackLayerReleased(page);
    };

    await id('btn-open-test-print').click();
    await expect(id('test-print-dialog')).toContainText('Sample sheet');
    await expect(id('test-print-dialog')).toContainText('outside the selected range');
    await id('test-print-open-signatures-map').click();
    await expectPlan();
    const [first] = await Promise.all([page.waitForEvent('download'), id('sig-dialog-download-1').click()]);
    const firstPdf = await readDownloadBuffer(first);
    expectValidPdfBuffer(firstPdf);
    await closeMap();

    const findMap = async (query: string) => {
      await page.keyboard.press('Control+k');
      await id('command-palette-input').fill(query);
      await expect(id('palette-item-signatures-map')).toHaveAttribute('aria-selected', 'true');
      await expect(id('palette-item-page-range')).toHaveCount(0);
    };
    await findMap('reprint');
    await id('palette-item-signatures-map').click();
    await expectPlan();
    await closeMap();

    await findMap('balance');
    await id('command-palette-input').press('Enter');
    await expectPlan();
    await closeMap();

    await findMap('signature ZIP');
    await id('command-palette-input').press('Enter');
    await expectPlan();
    const [zip] = await Promise.all([page.waitForEvent('download'), id('btn-download-all-sigs-zip').click()]);
    const entries = expectValidSignaturesZip(await readDownloadBuffer(zip), 4);
    expect(entries[0].data.equals(firstPdf)).toBe(true);
    await closeMap();

    await page.setViewportSize({ width: 390, height: 844 });
    await id('btn-pill-more').click();
    await id('btn-open-test-print').click();
    await id('test-print-open-signatures-map').click();
    await expectPlan();
    await closeMap();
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
    await markPrinterChecked(page);

    // The Sheets view carries no signature strip; the Status Bar "N signatures" opens the XL Signatures Map
    await expect(page.getByTestId('imposed-toolbar')).toBeVisible();
    await expect(page.getByTestId('status-open-signatures-map')).toContainText('10 signatures');
    await page.getByTestId('status-open-signatures-map').click();

    const sigDialog = page.getByTestId('signatures-dialog');
    await expect(sigDialog).toBeVisible();
    await showSignaturesView(page, 'map');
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

    // Page range (10-25) updates the Signatures map labels to reflect true source page numbers (pp. 10–25)
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(sigDialog).toBeVisible();
    await page.getByTestId('input-page-range').fill('10-25');
    await page.getByTestId('input-page-range').press('Enter');
    await showSignaturesView(page, 'map');
    await expect(page.getByTestId('sig-dialog-legend')).toContainText('Text (16)', { timeout: 20_000 });
    await expect(page.getByTestId('sig-dialog-row-1')).toContainText(/10–25/);
    await page.getByTestId('signatures-close').click();
    await expect(sigDialog).toBeHidden();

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

  test('Signatures and Creep previews draw every nested bifolium of a quarto or octavo sheet', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importPdfFromWelcome(page, 'ten-signatures.pdf', BIG_PDF_160, 'Ten Signature Compendium');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await openTab(page, 'print');

    const dialog = page.getByTestId('impose-options-dialog');
    // Fold is set on the ribbon here, sheets per signature in the Signatures dialog; both figures
    // are read in Impose & Sewing Options.
    const setFormat = async (name: RegExp, sheetsPerSig: string) => {
      await page.getByTestId('select-impose-format').click();
      await page.getByRole('option', { name }).click();
      await expect(page.getByTestId('select-impose-format')).toContainText(name);
      const signatures = await openSignatures(page, 'gatherings');
      const sheets = page.getByTestId('input-sheets-per-sig');
      await sheets.fill(sheetsPerSig);
      await sheets.press('Enter');
      await expect(sheets).toHaveValue(sheetsPerSig);
      await page.getByTestId('signatures-close').click();
      await expect(signatures).toBeHidden();
      await page.getByTestId('ribbon-impose-options').click();
      await expect(dialog).toBeVisible();
    };
    const gathering = page.getByTestId('impose-options-preview').locator('svg[data-drawn-bifolia]');
    const creep = page.getByTestId('impose-preview-creep');
    // Stacked turns a head-down pair back up as an open book: its numbers read upright, without the turned rule.
    const expectStackedUpright = async () => {
      await page.getByTestId('impose-preview-creep-view-stacked').click();
      const stacked = page.getByTestId('impose-preview-creep-stacked');
      await expect(pageLabels(stacked).first()).toBeVisible();
      const turns = await turnsOf(pageLabels(stacked));
      expect(turns.length).toBeGreaterThan(0);
      expect(turns.every((t) => t === 0)).toBe(true);
      await expect(stacked.getByTestId('impose-preview-turned-baseline')).toHaveCount(0);
    };

    // Octavo, one sheet per signature: one printed sheet folds into 4 nested bifolia.
    await setFormat(/Octavo/, '1');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '4');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '1');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '4');
    // Octavo opens the Creep tab on the Sheet view; the bifolia are counted on the Edge view.
    await page.getByTestId('impose-preview-creep-tab').click();
    await expect(page.getByTestId('impose-preview-creep-sheet')).toBeVisible();
    await page.getByTestId('impose-preview-creep-view-edge').click();
    await expect(creep).toHaveAttribute('data-bifolia-per-sheet', '4');
    await expect(creep).toHaveAttribute('data-drawn-bifolia', '4');
    await expectStackedUpright();
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    // Quarto, two sheets per signature: 2 sheets x 2 bifolia.
    await setFormat(/Quarto/, '2');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '2');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '2');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '4');
    await page.getByTestId('impose-preview-creep-tab').click();
    await expectStackedUpright();
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    // Sextodecimo (16-up), one sheet per signature: 1 sheet folds into 8 nested bifolia and offers per-leaf creep.
    await setFormat(/Sextodecimo/, '1');
    await page.getByTestId('impose-preview-folding').click();
    await expect(gathering).toHaveAttribute('data-bifolia-per-sheet', '8');
    await expect(gathering).toHaveAttribute('data-drawn-sheets', '1');
    await expect(gathering).toHaveAttribute('data-drawn-bifolia', '8');
    // A fold change returns the Creep tab to that fold's default view: Sheet, with all 16 pages.
    await page.getByTestId('impose-preview-creep-tab').click();
    const pageShifts = page.getByTestId('impose-preview-creep-sheet').locator('[data-creep-mm]');
    await expect(pageShifts).toHaveCount(16);
    await page.getByTestId('impose-preview-creep-view-edge').click();
    await expect(creep).toHaveAttribute('data-bifolia-per-sheet', '8');
    await expect(creep).toHaveAttribute('data-drawn-bifolia', '8');
    // Each page carries the engine's own shift: nested bifolia on one sheet creep by different amounts.
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    const creepMm = page.getByTestId('input-creep-mm');
    await creepMm.fill('0.6');
    await creepMm.press('Enter');
    await expect(creepMm).toHaveValue('0.6');
    await page.getByTestId('impose-preview-creep-view-sheet').click();
    await expect(pageShifts).toHaveCount(16);
    await expect
      .poll(async () => new Set(await pageShifts.evaluateAll((els) => els.map((el) => el.getAttribute('data-creep-mm')))).size)
      .toBeGreaterThan(1);
    await expectStackedUpright();
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    // Folio starts on Edge. Both Edge and Stacked show all four nested bifolia.
    await setFormat(/Folio/, '4');
    await page.getByTestId('impose-preview-creep-tab').click();
    await expect(creep).toHaveAttribute('data-view', 'edge');
    await expect(creep).toHaveAttribute('data-drawn-bifolia', '4');
    await page.getByTestId('impose-preview-creep-view-stacked').click();
    await expect(page.getByTestId('impose-preview-creep-stacked')).toHaveAttribute('data-layers', '4');
    await dialog.getByRole('button', { name: 'Close' }).click();
  });

  test('Auto creep shows the applied creep read-only and keeps the stored manual value', async ({ page }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importPdfFromWelcome(page, 'ten-signatures.pdf', BIG_PDF_160, 'Ten Signature Compendium');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-options').click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
    await openOptionsSection(page, 'creep', 'impose-options-dialog');

    const creepMm = page.getByTestId('input-creep-mm');
    await creepMm.fill('0.3');
    await creepMm.press('Enter');
    await expect(creepMm).toHaveValue('0.3');

    const mode = page.getByTestId('creep-mode-control');
    await expect(mode.getByRole('radio')).toHaveCount(2);
    await page.getByTestId('creep-mode-auto').click();
    await expect(creepMm).toHaveAttribute('readonly', '');
    await expect(creepMm).not.toHaveValue('0');
    await expect(creepMm).not.toHaveValue('0.3');
    const applied = await creepMm.inputValue();
    const disabledParity = await page.evaluate(
      () =>
        (window as unknown as { __quireAgent: { auditLayout: () => { disabledParityIssues: unknown[] } } })
          .__quireAgent.auditLayout().disabledParityIssues,
    );
    expect(disabledParity, 'read-only field is not styled as disabled').toEqual([]);

    // Focusable, but End (exact max) and the arrow step write nothing.
    await creepMm.focus();
    await page.keyboard.press('End');
    await page.keyboard.press('ArrowUp');
    await expect(creepMm).toHaveValue(applied);
    await creepMm.blur();
    await expect(creepMm).toHaveValue(applied);

    // The pair is keyboard operable: an arrow key moves back to Manual.
    await page.getByTestId('creep-mode-auto').focus();
    await page.keyboard.press('ArrowLeft');
    await expect(page.getByTestId('creep-mode-manual')).toHaveAttribute('aria-checked', 'true');
    await expect(creepMm).not.toHaveAttribute('readonly');
    await expect(creepMm).toHaveValue('0.3');
  });
});

/** The page numbers a figure draws. */
function pageLabels(figure: Locator) {
  return figure.locator('[data-page-label]');
}

/** Each element's turn on screen in whole degrees, from the CSS transforms on it and its ancestors. */
function turnsOf(elements: Locator) {
  return elements.evaluateAll((els) =>
    els.map((el) => {
      let m = new DOMMatrixReadOnly();
      for (let node: Element | null = el; node; node = node.parentElement) {
        const t = getComputedStyle(node).transform;
        if (t && t !== 'none') m = new DOMMatrixReadOnly(t).multiply(m);
      }
      return Math.round((Math.atan2(m.b, m.a) * 180) / Math.PI + 360) % 360;
    }),
  );
}

/** Tutorial book open, tutorial closed, Print tab shown; the fold is picked on the ribbon. */
async function openTutorialImpose(page: Page, viewport: { width: number; height: number }, fold?: RegExp) {
  await openStudio(page, viewport);
  await startTutorialFromWelcome(page);
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
  await closeTutorialGuide(page);
  await openTab(page, 'print');
  if (fold) {
    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: fold }).click();
    await expect(page.getByTestId('select-impose-format')).toContainText(fold);
  }
  await page.getByTestId('ribbon-impose-options').click();
  await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
}

test('the signature map and PDF sidebar reveal the current gathering without following every page turn', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importPdfFromWelcome(page, 'long.pdf', buildSamplePdf({ pages: 320, title: 'Gatherings' }), 'Gatherings');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await dismissVisibleNotices(page);
  const last = id('pdf-sig-jump-20');
  const second = id('pdf-sig-jump-2');
  const mapRow = id('sig-dialog-row-20');
  await last.click();
  await expect(last).toHaveAttribute('aria-current', 'true');
  await id('status-open-signatures-map').click();
  await showSignaturesView(page, 'map');
  await expect(mapRow).toHaveAttribute('aria-current', 'true');
  await expect(mapRow).toBeInViewport({ ratio: 1 });
  await id('sig-dialog-jump-2').click();
  await expect(second).toHaveAttribute('aria-current', 'true');
  await expect(second).toBeInViewport({ ratio: 1 });
  await expect(last).not.toHaveAttribute('aria-current', 'true');

  // Browsing other rows is intentional. Turning within the same gathering keeps that scroll.
  await last.scrollIntoViewIfNeeded();
  await expect(second).not.toBeInViewport();
  await id('btn-next-sheet').click();
  await expect(id('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');
  await expect(last).toBeInViewport({ ratio: 1 });
  await expect(second).toHaveAttribute('aria-current', 'true');

  // The phone drawer remounts each time it opens.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(id('left-pane')).toBeHidden();
  await id('ribbon-tab-print').click();
  await id('ribbon-signatures-map').click();
  await showSignaturesView(page, 'map');
  await id('sig-dialog-jump-20').click();
  await expect(id('signatures-dialog')).toBeHidden();
  await expectBackLayerReleased(page);
  await id('toggle-left-pane').click();
  await expect(last).toHaveAttribute('aria-current', 'true');
  await expect(last).toBeInViewport({ ratio: 1 });
});

test('sheet and light table follow selected PDF page sizes, numbers and turns, leaving unused slots blank', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 1366, height: 768 });
  const pdf = buildSamplePdf({
    pages: 10, title: 'Plates', pageSizesMm: { 9: [60, 96], 10: [120, 72] },
  });
  await importPdfFromWelcome(page, 'plates.pdf', pdf, 'Plates');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await openSignatures(page, 'gatherings');
  await setField(page, 'input-page-range', '9,10');
  await id('signatures-close').click();
  await id('ribbon-impose-options').click();
  await id('impose-preview-sheet').click();
  const face = id('impose-preview-sheet-face');
  const labels = pageLabels(face);
  const checkSide = async (number: string, ratio: number) => {
    await expect(labels).toHaveText([number]);
    const block = face.getByTestId('impose-preview-page-block').filter({ has: page.locator('[data-page-label]') });
    await expect.poll(async () => {
      const box = await block.boundingBox();
      return box ? box.width / box.height : null;
    }).toBeCloseTo(ratio, 2);
  };
  await checkSide('9', 60 / 96);
  await page.setViewportSize({ width: 390, height: 844 });
  await checkSide('9', 60 / 96);
  await id('impose-preview-side').click();
  await checkSide('10', 120 / 72);
  // The source rotation is Page & Paper's; Impose Options draws the turn it sets.
  await id('impose-options-close').click();
  await page.setViewportSize({ width: 1366, height: 768 });
  await id('ribbon-impose-page-paper').click();
  await pickOption(page, 'select-source-rotation', 'Odd clockwise, even counter');
  await id('page-paper-close').click();
  await id('ribbon-impose-options').click();
  await id('impose-preview-sheet').click();
  if ((await id('impose-preview-side').getAttribute('aria-pressed')) !== 'true') await id('impose-preview-side').click();
  await checkSide('10', 72 / 120);
  await id('impose-preview-duplex').click();
  const front = pageLabels(id('impose-preview-front-blocks'));
  const back = pageLabels(id('impose-preview-back-blocks'));
  await expect(front).toHaveText(['9']);
  await expect(back).toHaveText(['10']);
  await expect.poll(() => turnsOf(front)).toEqual([90]);
  // Viewing the back through the sheet reverses the counter-clockwise turn.
  await expect.poll(() => turnsOf(back)).toEqual([90]);
});

test('Sheets follows PDF print layers while Spread keeps the on-screen notes', async ({ page }) => {
  await openStudio(page);
  await importPdfFromWelcome(page, 'layers.pdf', buildLayeredPdf(), 'Layer proof');
  const patches = (stage: string) => page.getByTestId(stage).locator('canvas').first().evaluate((canvas) => {
    const pixels = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data;
    const colors = new Set<string>();
    for (let i = 0; i < pixels.length; i += 4) {
      const [r, g, b] = [pixels[i], pixels[i + 1], pixels[i + 2]];
      if (r > 220 && g < 40 && b < 40) colors.add('notes');
      if (g > 220 && r < 40 && b < 40) colors.add('artwork');
      if (b > 220 && r < 40 && g < 40) colors.add('registration');
    }
    return [...colors].sort();
  });
  await expect.poll(() => patches('imposed-sheet-stage')).toEqual(['artwork', 'registration']);
  await page.getByTestId('view-mode-spread').click();
  await expect.poll(() => patches('spread-stage')).toEqual(['notes', 'registration']);
});

test('trim guides protect the reverse side of the stack and return after excluding the large page', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 1366, height: 768 });
  const pdf = buildSamplePdf({
    pages: 6, widthMm: 76, heightMm: 127, title: 'Cut lines', pageSizesMm: { 6: [127, 190] },
  });
  await importPdfFromWelcome(page, 'cuts.pdf', pdf, 'Cut lines');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('ribbon-impose-options').click();
  await openOptionsSection(page, 'duplex', 'impose-options-dialog');
  await pickOption(page, 'select-duplex-mode-dialog', 'Fronts only');
  await id('impose-options-close').click();
  const setRange = async (range: string) => {
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-page-range', range);
    await id('signatures-close').click();
    await expect(id('signatures-dialog')).toBeHidden();
  };
  const inspect = async () => {
    await openImposeOptions(page, 'marks');
    await id('impose-preview-sheet').click();
  };
  await setRange('1,6');
  await inspect();
  await id('switch-trim-marks-dialog').click();
  await id('switch-spine-bounds').click();
  await expect(id('impose-options-warnings')).toContainText(/p\. 6 · Trim marks and spine ticks omitted/);
  await expect(id('trim-marks-suppressed-note')).toBeVisible();
  await expect(id('spine-ticks-suppressed-note')).toBeVisible();
  await expect(id('schematic-trim-marks')).toHaveCount(0);
  await id('impose-options-close').click();
  await setRange('1-4');
  await inspect();
  await expect(id('schematic-trim-marks').first()).toBeVisible();
  await expect(id('trim-marks-suppressed-note')).toHaveCount(0);
  await expect(id('spine-ticks-suppressed-note')).toHaveCount(0);
});

test('Single Booklet removes custom padding even when Uniform was on and the old plan exceeds the booklet limit', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const pdf = buildSamplePdf({ pages: 17, title: 'One Gathering' });
  await importPdfFromWelcome(page, 'booklet.pdf', pdf, 'One Gathering');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('status-open-signatures-map').click();
  await id('sig-dialog-uniform-sigs').click();
  await expect(id('sig-dialog-uniform-sigs')).toBeChecked();
  await setField(page, 'input-custom-signatures', '64, 1');
  const telemetry = () => page.evaluate(() => window.__quireAgent.getCraftTelemetry());
  await expect.poll(telemetry).toMatchObject({ sheets: 65, signatures: 2 });
  await id('select-sig-preset').click();
  const booklet = page.getByRole('option', { name: 'Single Booklet' });
  await expect(booklet).toBeEnabled();
  await booklet.click();
  await expect(id('select-sig-preset')).toContainText('Single Booklet');
  await expect(id('input-custom-signatures')).toHaveValue('');
  await expect(id('input-sheets-per-sig')).toHaveValue('5');
  await expect.poll(telemetry).toMatchObject({ sheets: 5, blanks: 3, signatures: 1 });
  await expect(id('sig-dialog-uniform-sigs')).toBeChecked();
  await id('signatures-view-map').click();
  await expect(id('sig-dialog-row-1')).toContainText('1–17');
  await expect(id('sig-dialog-row-2')).toHaveCount(0);
});

test('a uniform schedule shows its extra paper and leads straight back to the switch', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const pdf = buildSamplePdf({ pages: 17, widthMm: 128, heightMm: 190, title: 'Paper Cost' });
  await importPdfFromWelcome(page, 'cost.pdf', pdf, 'Paper Cost');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await markPrinterChecked(page);
  await id('status-open-signatures-map').click();
  await id('sig-dialog-uniform-sigs').click();
  await expect(id('sig-dialog-uniform-sigs')).toBeChecked();
  await id('signatures-close').click();
  await id('ribbon-impose-download').click();
  await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
  await id('preflight-inspect').click();
  await expect(id('craft-inspector-body')).toContainText('3 extra sheets to the book (12 blank pages)');
  await id('craft-inspector-body').getByRole('button', { name: 'Uniform signatures' }).click();
  await expect(id('sig-dialog-uniform-sigs')).toBeInViewport({ ratio: 1 });
  await id('sig-dialog-uniform-sigs').click();
  await id('signatures-close').click();
  await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry()))
    .toMatchObject({ sheets: 5, blanks: 3 });
  await expect(id('status-warnings')).toHaveCount(0);
});

test('signature downloads review only the printable annotations in that file while the canvas is stale', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const pdf = buildSamplePdf({
    title: 'Stamp collection', pages: 32, widthMm: 128, heightMm: 190,
    missingStampPages: [18], staleFieldPage: 20,
  });
  await importPdfFromWelcome(page, 'stamps.pdf', pdf, 'Stamp collection');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await markPrinterChecked(page);
  await id('status-open-signatures-map').click();

  // The new sheets are deferred until the dialog closes.
  await id('sig-dialog-uniform-sigs').click();
  await expect(id('sig-dialog-uniform-sigs')).toBeChecked();
  await id('signatures-view-map').click();
  const downloads: string[] = [];
  page.on('download', (file) => downloads.push(file.suggestedFilename()));
  for (const target of ['sig-dialog-download-2', 'btn-download-all-sigs-zip']) {
    const previous = downloads.length;
    await id(target).click();
    // The missing annotation on page 18 and the stale field on page 20, counted once each.
    await expect(id('preflight-findings')).toContainText(/2\s*layout and binding warnings/);
    await expect(id('export-preflight-dialog')).not.toContainText(/(?:DRAFT|FINAL) VALUE/);
    expect(downloads).toHaveLength(previous);
    const [file] = await Promise.all([
      page.waitForEvent('download'), id('preflight-download-anyway').click(),
    ]);
    const bytes = await readDownloadBuffer(file);
    if (target.endsWith('zip')) expectValidSignaturesZip(bytes, 2);
    else expectValidPdfBuffer(bytes);
  }
  const [clean] = await Promise.all([page.waitForEvent('download'), id('sig-dialog-download-1').click()]);
  expectValidPdfBuffer(await readDownloadBuffer(clean));
  await expect(id('export-preflight-dialog')).toHaveCount(0);
  expect(downloads).toHaveLength(3);
  await id('signatures-close').click();
  await id('ribbon-impose-download').click();
  await expect(id('preflight-findings')).toContainText(/2\s*layout and binding warnings/);
  await id('preflight-inspect').click();
  await expect(id('craft-inspector-body')).toContainText('Page 20 has 1 field that may print blank');
  expect(downloads).toHaveLength(3);
});

test('inspect keeps the reprint page when the book clips a different page', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const pdf = buildSamplePdf({
    title: 'Back register', pages: 12, widthMm: 148.5, heightMm: 210,
    pageSizesMm: { 9: [100, 160], 10: [100, 210], 11: [100, 160], 12: [100, 160] },
  });
  await importPdfFromWelcome(page, 'register.pdf', pdf, 'Back register');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('ribbon-impose-options').click();
  await openOptionsSection(page, 'duplex', 'impose-options-dialog');
  await setField(page, 'input-offset-x', '6');
  await setField(page, 'input-offset-y', '6');
  await id('impose-options-close').click();
  await openSignatures(page, 'gatherings');
  await setField(page, 'input-custom-signatures', '1, 1, 1, 1');
  await id('signatures-view-map').click();
  await id('sig-dialog-download-3').click();
  // A PDF page's ink is unknown, so a shift that only overhangs its box is a note, not counted.
  await expect(id('preflight-findings')).toContainText(/2\s*layout and binding warnings/);
  await id('preflight-inspect').click();
  const inspector = id('craft-inspector-body');
  await expect(inspector).toContainText('Signature 3 PDF');
  await expect(id('inspector-info-notes')).toContainText('The print shift clips a page on the back');
  const links = inspector.getByTestId('inspector-warning-page');
  await expect(links.filter({ hasText: /\b2$/ }).first()).toBeVisible();
  await links.filter({ hasText: /\b10$/ }).first().click();
  await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().activeSpreadPage)).toBe(10);
});

test('a blank print pass warns only on the affected reprint and locates its source page', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const pdf = buildSamplePdf({ pages: 9, widthMm: 128, heightMm: 190, title: 'Paired Pass' });
  await importPdfFromWelcome(page, 'paired.pdf', pdf, 'Paired Pass');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await markPrinterChecked(page);
  await openSignatures(page, 'gatherings');
  await setField(page, 'input-custom-signatures', '2, 1');
  await id('signatures-close').click();
  await openImposeOptions(page, 'duplex');
  await pickOption(page, 'select-duplex-mode-dialog', 'Backs only');
  const message = 'Backs only prints no book content for signature 2';
  await expect(id('impose-options-warnings')).toContainText(message);
  await id('impose-options-close').click();
  await id('ribbon-signatures-map').click();
  await showSignaturesView(page, 'map');
  const [first] = await Promise.all([page.waitForEvent('download'), id('sig-dialog-download-1').click()]);
  expectValidPdfBuffer(await readDownloadBuffer(first));
  await id('sig-dialog-download-2').click();
  await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
  await id('preflight-inspect').click();
  const inspector = id('craft-inspector-body');
  await expect(inspector).toContainText(message);
  await expect(inspector.getByTestId('inspector-warning-page')).toContainText('9');
  await inspector.getByRole('button', { name: 'Printer mode' }).click();
  await expect(id('select-duplex-mode-dialog')).toBeInViewport({ ratio: 1 });
  await pickOption(page, 'select-duplex-mode-dialog', 'Fronts only');
  await expect(id('impose-options-warnings')).toHaveCount(0);
  await id('impose-options-close').click();
  await expect(id('status-warnings')).toHaveCount(0);
});

test('blank-only signatures have a Sheets target but no source spread', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importPdfFromWelcome(page, 'short.pdf', buildSamplePdf({ pages: 16, title: 'Padded' }), 'Padded');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await openSignatures(page, 'gatherings');
  await setField(page, 'input-custom-signatures', '4, 4');
  await id('signatures-close').click();
  const blanks = id('pdf-sig-jump-2');
  await expect(blanks).toContainText('Blanks');
  await id('view-mode-spread').click();
  await expect(blanks).toBeDisabled();
  await expect(id('pdf-sig-jump-1')).toBeEnabled();
  await id('view-mode-imposed').click();
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await blanks.click();
  await expect(id('imposed-toolbar')).toHaveAttribute('data-quire-sheet-index', '5');
  await expect(blanks).toHaveAttribute('aria-current', 'true');
});

test('changing the print pass during a download requires a fresh click', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importPdfFromWelcome(page, 'passes.pdf', buildSamplePdf({ pages: 16, title: 'Passes' }), 'Passes');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  const choosePass = async (name: string) => {
    await id('ribbon-impose-options').click();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await pickOption(page, 'select-duplex-mode-dialog', name);
    await id('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    await expect(id('ribbon-impose-download')).toHaveAccessibleName(`Print Sheets PDF · ${name}`);
  };
  const downloads: string[] = [];
  page.on('download', (file) => downloads.push(file.suggestedFilename()));
  const replies = await withImpositionReplies(page, async (hold) => {
    await hold(() => choosePass('Fronts only'), async ({ patch, ok }) => {
      expect(ok).toBe(true);
      expect(patch.duplex_mode).toBe('fronts_only');
      await id('ribbon-impose-download').click();
      await choosePass('Backs only');
    });
    await expect(id('toast-warn').filter({ hasText: 'Export stopped' })).toBeVisible();
    expect(downloads).toEqual([]);
    await page.keyboard.press('Control+k');
    await id('command-palette-input').fill('download print');
    const retry = id('palette-item-download-sheets');
    await expect(retry).toContainText('Backs only');
    const download = page.waitForEvent('download');
    await retry.click();
    await expect(id('export-preflight-dialog')).toContainText('Backs only');
    await confirmPrintCheck(page);
    expectValidPdfBuffer(await readDownloadBuffer(await download));
    expect(downloads).toEqual([expect.stringContaining('-backs-')]);
  });
  expect(replies.map(({ patch }) => patch.duplex_mode)).toEqual(['fronts_only', 'backs_only']);
  expect(replies.map(({ ok }) => ok)).toEqual([true, true]);
});

test('Change on the print check comes back to it with the new choices, and Download prints them', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importPdfFromWelcome(page, 'change.pdf', buildSamplePdf({ pages: 16, title: 'Change' }), 'Change');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('ribbon-impose-download').click();
  await expect(id('preflight-choices')).toContainText(/Both sides, flip on (?:short|long) edge/);
  await expect(id('preflight-highlight')).toHaveCount(0);
  // Each Change opens the dialog and section that hold its own setting, and closing comes back to the check.
  for (const [row, prefix, section, control] of [
    ['paper', 'page-paper', 'paper', 'select-sheet-preset-dialog'],
    ['fold', 'page-paper', 'paper', 'select-impose-format-dialog'],
    ['sides', 'impose-options', 'duplex', 'select-duplex-mode-dialog'],
  ]) {
    await id(`preflight-change-${row}`).click();
    await expect(id('export-preflight-dialog')).toHaveCount(0);
    const dialog = id(`${prefix}-dialog`);
    // A PDF's Page & Paper holds one section, so it shows no section rail.
    if (prefix === 'impose-options') {
      await expect(dialog.getByTestId(`options-section-${section}`)).toHaveAttribute('aria-selected', 'true');
    } else {
      await expect(dialog.getByTestId('options-section-margins')).toHaveCount(0);
    }
    await expect(dialog.getByTestId(control)).toBeInViewport();
    if (row === 'sides') break;
    await id(`${prefix}-close`).click();
    await expect(id('preflight-choices')).toBeVisible({ timeout: 60_000 });
  }
  await pickOption(page, 'select-duplex-mode-dialog', 'Fronts only');
  const download = page.waitForEvent('download');
  await id('impose-options-close').click();
  await expect(id('preflight-choices')).toContainText('Fronts only', { timeout: 60_000 });
  await expect(id('preflight-highlight')).toHaveText(
    'This file has one side of each sheet. Download the backs separately.',
  );
  await confirmPrintCheck(page);
  expect((await download).suggestedFilename()).toContain('-fronts-');
});

test('the print check names an unchecked printer, and one calibration value checks it', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importPdfFromWelcome(page, 'unchecked.pdf', buildSamplePdf({ pages: 16, title: 'Unchecked' }), 'Unchecked');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await id('ribbon-impose-download').click();
  await expect(id('preflight-choices')).toContainText('Not checked');
  // The Printer row is its one mention: the findings do not count it again.
  await expect(id('preflight-findings')).toHaveCount(0);
  const check = id('preflight-change-printer');
  await expect(check).toHaveText('Check printer');
  await check.click();
  await expect(id('export-preflight-dialog')).toHaveCount(0);
  const dialog = id('impose-options-dialog');
  await expect(dialog.getByTestId('options-section-duplex')).toHaveAttribute('aria-selected', 'true');
  await expect(id('input-print-offset-x')).toBeInViewport();
  await setField(page, 'input-print-offset-x', '0.5');
  await expect(id('impose-options-printer-true')).toHaveCount(0);
  await id('impose-options-close').click();
  await expect(id('preflight-choices')).toContainText('Image shift +0.5 / 0 mm', { timeout: 60_000 });
  await expect(id('preflight-change-printer')).toHaveText('Change');
  // The sample's pages fill the sheet, so the 0.5 mm shift moves their edges off it. Only the
  // page box of an imported page is known, so that is a note, never a finding.
  await expect(id('preflight-findings')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(id('export-preflight-dialog')).toHaveCount(0);
  await expect(id('status-warnings')).toHaveCount(0);
  await id('status-inspector-toggle').click();
  await expect(id('inspector-tab-warnings')).toHaveAccessibleName(/, 0$/);
  await expect(id('inspector-info-notes')).toContainText('The print shift clips a page');
  await expect(id('craft-inspector-body')).not.toContainText('Printer not checked');
});

const catalogs = Object.fromEntries(
  (['en', 'de', 'fr'] as const).map((code) => [
    code,
    JSON.parse(readFileSync(new URL(`../src/i18n/locales/${code}.json`, import.meta.url), 'utf8')) as Record<string, string>,
  ]),
);

for (const [locale, code] of [['en-US', 'en'], ['de-DE', 'de'], ['fr-FR', 'fr']] as const) {
  test.describe(`Printer & duplex in ${code}`, () => {
    test.use({ locale });

    test('the calibration note spans the section and the printer buttons line up under Back', async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      const row = (field: string) => page.locator(`[data-field="${field}"]`);
      await openStudio(page, { width: 1366, height: 768 });
      await importPdfFromWelcome(page, 'aligned.pdf', buildSamplePdf({ pages: 16, title: 'Aligned' }), 'Aligned');
      await openImposeOptions(page, 'duplex');
      const note = id('impose-options-calibration-note');
      await expect(note).toHaveText(catalogs[code]['impose.calibrationNote']);
      await expect(row('calibration_sheet')).toContainText(catalogs[code]['impose.calibrationSheetLabel']);
      await expect(id('impose-options-printer-true')).toBeVisible();
      for (const theme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme: theme });
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        for (const viewport of [{ width: 1366, height: 768 }, { width: 1024, height: 768 }, { width: 390, height: 844 }]) {
          const where = `${code}, ${theme}, ${viewport.width}x${viewport.height}`;
          await page.setViewportSize(viewport);
          await row('printer_checked').scrollIntoViewIfNeeded();
          const box = async (locator: Locator) => (await locator.boundingBox())!;
          const [back, sheet, prints] = await Promise.all(
            ['back_offset_y_mm', 'calibration_sheet', 'printer_checked'].map((field) => box(row(field).locator(':scope > :last-child'))),
          );
          const [noteRow, noteBox] = await Promise.all([box(row('calibration_note')), box(note)]);
          // The note fills its row, label column included; each button starts in the control
          // column of the Back field above it, never flush left under the note.
          expect(noteBox.x - noteRow.x, where).toBeLessThan(2);
          expect(noteRow.x + noteRow.width - (noteBox.x + noteBox.width), where).toBeLessThan(2);
          for (const button of [sheet, prints]) expect(Math.abs(button.x - back.x), where).toBeLessThan(1);
          if (viewport.width > 390) expect(sheet.x - noteBox.x, where).toBeGreaterThan(40);
          await expect
            .poll(() =>
              page.evaluate(() => {
                const audit = window.__quireAgent.auditLayout();
                return {
                  clipped: audit.clippedControls,
                  overflow: audit.horizontalOverflows,
                  overlapping: audit.overlappingControls,
                  contrast: audit.contrastIssues,
                };
              }),
            { message: where })
            .toEqual({ clipped: [], overflow: [], overlapping: [], contrast: [] });
        }
      }
    });
  });
}

test('a ! entry leaves its pages out of the plan, and a range that leaves none says why in German', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const de = catalogs.de;
  const selected = (count: number) =>
    de['warn.pageRangeSelected'].replace('{selected}', String(count)).replace('{total}', '16');
  await page.addInitScript(() => window.localStorage.setItem('quire.locale', 'de'));
  await openStudio(page);
  await importPdfFromWelcome(page, 'covers.pdf', buildSamplePdf({ pages: 16, title: 'Covers' }), 'Covers');
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await openSignatures(page, 'gatherings');
  const range = id('input-page-range');
  await expect(range).toHaveAttribute('placeholder', de['impose.pageRangePlaceholder']);
  await setField(page, 'input-page-range', '!1');
  await expect(id('signatures-warnings')).toContainText(selected(15));
  await expect(id('page-range-error')).toHaveCount(0);
  await range.fill('1-16, !1-');
  await range.press('Enter');
  await expect(id('page-range-error')).toHaveText(de['impose.pageRangeError.empty']);
  await setField(page, 'input-page-range', '!1, !16');
  await expect(id('page-range-error')).toHaveCount(0);
  await expect(id('signatures-warnings')).toContainText(selected(14));
});

test('the active print pass is visible before the first sheet or one-click export', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const epub = buildSampleEpub({ title: 'Printer passes', chapters: 2, paragraphsPerChapter: 2 });
  await importEpubFromWelcome(page, 'passes.epub', epub, 'Printer passes');
  await id('ribbon-tab-print').click();
  for (const mode of ['Fronts only', 'Backs only', 'Both sides by hand', 'Both sides']) {
    await id('ribbon-impose-options').click();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await pickOption(page, 'select-duplex-mode-dialog', mode);
    await id('impose-options-dialog').getByRole('button', { name: 'Close' }).click();
    const auto = mode === 'Both sides';
    await expect(id('imposed-empty-stage')).toContainText(auto ? 'print-ready duplex sheets' : mode);
    await expect(id('ribbon-impose-download')).toHaveAccessibleName(
      auto ? 'Print Sheets PDF' : `Print Sheets PDF · ${mode}`,
    );
    await page.keyboard.press('Control+k');
    await id('command-palette-input').fill('download print');
    await expect(id('palette-item-download-sheets')).toContainText(auto ? 'printing and folding' : mode);
    await page.keyboard.press('Escape');
    await expect(id('command-palette')).toBeHidden();
    if (!auto) {
      await page.setViewportSize({ width: 390, height: 844 });
      await expect(id('view-mode-imposed')).toHaveAttribute('data-q-tip', `Sheets · ${mode}`);
      await id('ribbon-tab-print').click();
      const printer = id('phone-ribbon-sheet').getByTestId('select-duplex-mode');
      await expect(printer).toContainText(mode);
      await expect(printer).toBeInViewport();
      await id('phone-ribbon-close').click();
      await expectBackLayerReleased(page);
      await page.setViewportSize({ width: 1366, height: 768 });
    }
  }
});

test('the last signature opens on the right sheet when the printer mode changes the output length', async ({ page }) => {
  await openStudio(page, { width: 1280, height: 800 });
  await importPdfFromWelcome(page, 'ten-signatures.pdf', BIG_PDF_160, 'Ten Signature Compendium');
  await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
  for (const mode of ['Fronts only', 'Backs only', 'Both sides by hand', 'Both sides']) {
    await page.getByTestId('ribbon-impose-options').click();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await pickOption(page, 'select-duplex-mode-dialog', mode);
    await page.getByTestId('impose-options-close').click();
    await page.getByTestId('ribbon-signatures-map').click();
    await showSignaturesView(page, 'map');
    await page.getByTestId('sig-dialog-jump-10').click();
    await expect(page.getByTestId('imposed-toolbar')).toContainText('Sig 10');
    if (mode === 'Both sides by hand') {
      await page.getByTestId('sheet-side-switch').click();
      await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');
    }
    await expect(page.getByTestId('pdf-sig-jump-10')).toHaveAttribute('aria-current', 'true');
    await page.getByTestId('status-open-signatures-map').click();
    await showSignaturesView(page, 'map');
    await expect(page.getByTestId('sig-dialog-row-10')).toHaveAttribute('aria-current', 'true');
    const pass = page.getByTestId('sig-dialog-pass');
    if (mode === 'Both sides') {
      await expect(pass).toHaveCount(0);
    } else {
      await expect(pass).toHaveText(mode);
      await expect(pass).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId('sig-dialog-download-10')).toHaveAccessibleDescription(mode);
      await expect(page.getByTestId('btn-download-all-sigs-zip')).toHaveAccessibleDescription(mode);
    }
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('signatures-dialog')).toBeHidden();
  }
});

test('Creep follows the innermost sheet when the largest signature moves or ties', async ({ page }) => {
  await openStudio(page, { width: 1366, height: 800 });
  await importPdfFromWelcome(page, 'folio.pdf', buildSamplePdf({ pages: 16, title: 'Folio' }), 'Folio');
  await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible();
  await dismissVisibleNotices(page);
  const stacked = page.getByTestId('impose-preview-creep-stacked');
  for (const [sizes, pages] of [
    ['1, 2, 1', ['10', '7']],
    ['1, 1, 2', ['14', '11']],
    ['2, 2', ['6', '3']],
  ] as const) {
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', sizes);
    await page.getByTestId('signatures-close').click();
    await openImposeOptions(page, 'creep');
    await page.getByTestId('impose-preview-creep-view-stacked').click();
    await expect(stacked.locator('[data-page-label]')).toHaveText([...pages]);
    await page.getByTestId('impose-options-close').click();
  }
});

test('Creep draws from one live geometry request per step and saves the last setting on close', async ({ page }) => {
  await openTutorialImpose(page, { width: 1366, height: 800 });
  await openOptionsSection(page, 'creep', 'impose-options-dialog');
  const edge = page.getByTestId('impose-preview-creep-edge-block').last();
  await expect(edge).toBeVisible();
  await expect(page.getByTestId('impose-preview-stage')).not.toHaveAttribute('aria-busy', 'true');
  type Traced = Window & { creepCommands?: string[]; failNextPreview?: boolean };
  await page.evaluate(() => {
    const events: string[] = [];
    (window as Traced).creepCommands = events;
    const refuse = (command?: string) => {
      if (command === 'preview_imposition' || command === 'set_imposition' || command === 'inspect_structure') {
        events.push(command);
      }
      if (command !== 'preview_imposition' || !(window as Traced).failNextPreview) return false;
      (window as Traced).failNextPreview = false;
      return true;
    };
    if (document.querySelector('[data-quire-runtime="local_native"]')) {
      const send = window.fetch;
      window.fetch = async (...args) => {
        const [url, init] = args;
        if (typeof url === 'string' && typeof init?.body === 'string') {
          const command = url.endsWith('/api/impose/preview') ? 'preview_imposition'
            : url.endsWith('/mcp') ? JSON.parse(init.body).params?.name : undefined;
          if (refuse(command)) throw new Error('Preview unavailable');
        }
        return send(...args);
      };
      return;
    }
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      const msg = args[0] as { id: number; method: string; args: Record<string, unknown>[] };
      if (msg.method === 'command' && refuse(Object.keys(msg.args[0])[0])) {
        queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', {
          data: { id: msg.id, ok: false, error: 'Preview unavailable', errorCode: 'internal' },
        })));
        return;
      }
      return post.apply(this, args as Parameters<Worker['postMessage']>);
    };
  });
  const commands = () => page.evaluate(() => (window as Traced).creepCommands);
  const input = page.getByTestId('input-creep-mm');
  for (let step = 0; step < 3; step++) {
    const previous = await input.inputValue();
    await input.press('ArrowUp');
    await expect(input).not.toHaveValue(previous);
    await expect(edge).toHaveAttribute('data-creep-mm', await input.inputValue());
  }
  const steps = Array<string>(3).fill('preview_imposition');
  expect(await commands()).toEqual(steps);
  // A refused request must replace the old diagram and leave a way to refresh the same value.
  await page.evaluate(() => { (window as Traced).failNextPreview = true; });
  await input.press('ArrowUp');
  const finalValue = await input.inputValue();
  const failure = page.getByTestId('impose-preview-error');
  await expect(failure.getByRole('alert')).toBeVisible();
  await expect(edge).toHaveCount(0);
  await failure.getByRole('button').click();
  await expect(edge).toHaveAttribute('data-creep-mm', finalValue);
  await page.getByTestId('impose-options-close').click();
  await expect.poll(commands).toEqual([
    ...steps, 'preview_imposition', 'preview_imposition', 'set_imposition', 'inspect_structure',
  ]);
  await page.getByTestId('ribbon-impose-options').click();
  await openOptionsSection(page, 'creep', 'impose-options-dialog');
  await expect(input).toHaveValue(finalValue);
});

async function setField(page: Page, testId: string, value: string) {
  const field = page.getByTestId(testId);
  await field.fill(value);
  await field.press('Enter');
  await expect(field).toHaveValue(value);
}

async function pickOption(page: Page, testId: string, name: string) {
  await page.getByTestId(testId).click();
  await page.getByRole('option', { name, exact: true }).click();
  await expect(page.getByTestId(testId)).toContainText(name);
}

/** The x and y of an element's computed CSS translate. */
async function translateOf(page: Page, testId: string) {
  return page.getByTestId(testId).evaluate((el) => {
    const m = new DOMMatrixReadOnly(getComputedStyle(el).transform);
    return { x: m.e, y: m.f };
  });
}

/** Whether the element is outlined in the color of the CSS custom property `token`. */
function outlineIn(target: Locator, token: string) {
  return target.evaluate((el, name) => {
    const probe = document.createElement('i');
    probe.style.color = `var(${name})`;
    el.append(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    const style = getComputedStyle(el);
    return style.outlineStyle !== 'none' && style.outlineColor === color;
  }, token);
}

/** Waits two animation frames, so style changes made now have been recalculated and painted. */
async function nextFrames(page: Page) {
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

/**
 * Every word and number the Signatures figure shows, in the drawing and as text: the ones under
 * 10 CSS px and the pairs whose boxes overlap.
 */
async function figureWords(page: Page) {
  return page.getByTestId('impose-preview-signatures').evaluate((figure) => {
    const pieces: { text: string; px: number; box: DOMRect }[] = [];
    for (const text of figure.querySelectorAll('text')) {
      const box = text.getBoundingClientRect();
      const ctm = text.getScreenCTM();
      if (!text.textContent?.trim() || box.width === 0 || !ctm) continue;
      pieces.push({ text: text.textContent, px: parseFloat(getComputedStyle(text).fontSize) * Math.hypot(ctm.a, ctm.b), box });
    }
    // Words outside the drawing: captions under it, and the title in the stage's foot on a phone.
    const prose = [figure, ...document.querySelectorAll('[data-testid="impose-preview-signatures-words"]')];
    const seen = new Set<Node>();
    for (const root of prose) {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
        acceptNode: (node) => (node.parentElement?.closest('svg') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
      });
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        if (seen.has(node) || !node.textContent?.trim()) continue;
        seen.add(node);
        const range = document.createRange();
        range.selectNodeContents(node);
        const px = parseFloat(getComputedStyle(node.parentElement!).fontSize);
        for (const box of range.getClientRects()) pieces.push({ text: node.textContent, px, box });
      }
    }
    const overlaps: string[] = [];
    pieces.forEach((a, i) => {
      for (const b of pieces.slice(i + 1)) {
        const x = Math.min(a.box.right, b.box.right) - Math.max(a.box.left, b.box.left);
        const y = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top);
        if (x > 0.5 && y > 0.5) overlaps.push(`${a.text} / ${b.text}`);
      }
    });
    return {
      count: pieces.length,
      small: pieces.filter(({ px }) => px < 10).map(({ text, px }) => `${text} ${px.toFixed(1)} px`),
      overlaps,
    };
  });
}

test.describe('Impose & Sewing Options figures', () => {
  const preview = (page: Page) => page.getByTestId('impose-options-preview');
  const figure = (page: Page) => preview(page).locator('[data-tab]');
  const stage = (page: Page) => page.getByTestId('impose-preview-stage');

  test('both folding previews follow the binding, custom gatherings and live collation switch', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    const spine = id('impose-preview-signatures').locator('[data-rib-bifolia]');
    const leftToRight = () => spine.locator('text').evaluateAll((labels) =>
      labels.sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x)
        .map((label) => label.textContent),
    );
    const bars = spine.locator('[data-link="collation"]');
    const firstBar = id('impose-preview-sig-collation');
    await openStudio(page, { width: 1366, height: 768 });
    await importPdfFromWelcome(page, 'spine.pdf', buildSamplePdf({ pages: 36, title: 'Spine' }), 'Spine');
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', '2, 3, 4');
    await showSignaturesView(page, 'folding');
    await expect(spine).toHaveAttribute('data-rib-bifolia', '2,3,4');
    await expect.poll(leftToRight).toEqual(['S3', 'S2', 'S1']);
    await id('signatures-close').click();

    await id('ribbon-impose-page-paper').click();
    await id('select-page-direction').click();
    await page.getByRole('option', { name: /Right-bound/i }).click();
    await id('page-paper-close').click();
    await openImposeOptions(page, 'marks');
    await id('impose-preview-folding').click();
    await expect(spine).toHaveAttribute('data-rib-bifolia', '2,3,4');
    await expect.poll(leftToRight).toEqual(['S1', 'S2', 'S3']);
    const toggle = id('switch-collation-marks-dialog');
    for (const enabled of [true, false, true]) {
      if (await toggle.isChecked() !== enabled) await toggle.click();
      await expect(firstBar).toHaveCount(enabled ? 1 : 0);
      await expect(bars).toHaveCount(enabled ? 3 : 0);
    }
    await id('impose-options-close').click();
    await openSignatures(page, 'gatherings');
    await showSignaturesView(page, 'folding');
    await expect(spine).toHaveAttribute('data-rib-bifolia', '2,3,4');
    await expect.poll(leftToRight).toEqual(['S1', 'S2', 'S3']);
    await expect(bars).toHaveCount(3);

    // Measure the ink once the figure has switched to its compact layout.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(id('impose-preview-signatures')).toHaveAttribute('data-fit', '');
    await expect.poll(async () => (await firstBar.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(2);
  });

  test('a sewing fit warning keeps its field in reach and clears from the print job after repair', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page, { width: 390, height: 844 });
    await importPdfFromWelcome(page, 'sewing.pdf', buildSamplePdf({ pages: 56, title: 'Sewing' }), 'Sewing');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await markPrinterChecked(page);
    await id('ribbon-tab-print').click();
    await id('ribbon-impose-options').click();
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await pickOption(page, 'select-sewing-mode', 'Outside spine');
    const warning = id('impose-options-warnings');
    const marks = id('schematic-printed-ink').locator(':scope > i');
    const tape = id('input-sewing-tape');
    await setField(page, 'input-sewing-stations', '9');
    await setField(page, 'input-sewing-tape', '20');
    await expect(marks).toHaveCount(16);
    await expect(warning).toHaveCount(0);
    await setField(page, 'input-sewing-tape', '25');
    await expect(warning).toContainText('Sewing marks omitted');
    await expect(warning).toBeInViewport({ ratio: 1 });
    await expect(tape).toBeFocused();
    await expect(tape).toBeInViewport({ ratio: 1 });
    await expect(marks).toHaveCount(0);
    await id('impose-options-close').click();
    await expect(id('impose-options-dialog')).toBeHidden();
    await expectBackLayerReleased(page);
    await id('ribbon-tab-print').click();
    await id('ribbon-impose-download').click();
    await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
    await id('preflight-inspect').click();
    const inspector = id('craft-inspector-body');
    await inspector.getByRole('button', { name: 'Sewing station marks' }).click();
    await expect(id('options-section-marks')).toHaveAttribute('aria-selected', 'true');
    await expect(id('input-sewing-stations')).toBeInViewport({ ratio: 1 });
    await setField(page, 'input-sewing-tape', '20');
    await expect(warning).toHaveCount(0);
    await expect(marks).toHaveCount(16);
    await id('impose-options-close').click();
    await expect(inspector).toBeVisible();
    await expect(inspector).not.toContainText('Sewing marks omitted');
    await expect(id('status-warnings')).toHaveCount(0);
  });

  test('a missing collation step can be repaired from its signature preflight', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page);
    // S5 is in the middle of this spine and remains visible before the drawing's gap.
    const pdf = buildSamplePdf({ pages: 36, widthMm: 32, heightMm: 30, title: 'Miniature' });
    await importPdfFromWelcome(page, 'miniature.pdf', pdf, 'Miniature');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', Array(9).fill(1).join(', '));
    await id('signatures-close').click();
    await openImposeOptions(page, 'marks');
    const collation = id('switch-collation-marks-dialog');
    if (!await collation.isChecked()) await collation.click();
    await pickOption(page, 'select-sewing-mode', 'Outside spine');
    await pickOption(page, 'select-sewing-style', 'Hairline tick');
    await setField(page, 'input-sewing-margin', '13');
    await setField(page, 'input-sewing-stations', '11');
    const warning = 'Sewing marks obscure the collation bar on signature 5';
    await expect(id('impose-options-warnings')).toContainText(warning);
    const bars = id('impose-preview-bookblock-shape').locator('[data-link="collation"]');
    await id('impose-preview-folding').click();
    await expect(bars).toHaveCount(5);
    await id('impose-options-close').click();
    await id('status-open-signatures-map').click();
    await showSignaturesView(page, 'folding');
    await expect(bars).toHaveCount(5);
    await showSignaturesView(page, 'map');
    await id('sig-dialog-download-5').click();
    await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
    await id('preflight-inspect').click();
    await expect(id('craft-inspector-body')).toContainText(warning);
    await id('craft-inspector-body').getByRole('button', { name: 'Sewing station marks' }).click();
    await expect(id('select-sewing-mode')).toBeInViewport();
    await pickOption(page, 'select-sewing-mode', 'Signature centerfold');
    await expect(id('impose-options-warnings')).toHaveCount(0);
    await expect(collation).toBeChecked();
    await id('impose-preview-folding').click();
    await expect(bars).toHaveCount(6);
    await id('impose-options-close').click();
    await expect(id('craft-inspector-body')).not.toContainText(warning);
  });

  test('back registration checks printed marks even when all source pages fit', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page, { width: 1366, height: 768 });
    const pdf = buildSamplePdf({ pages: 16, widthMm: 128, heightMm: 190, title: 'Registration' });
    await importPdfFromWelcome(page, 'marks.pdf', pdf, 'Registration');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await id('ribbon-tab-print').click();
    await id('ribbon-impose-options').click();
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await id('switch-trim-marks-dialog').click();
    await id('switch-fold-marks-dialog').click();
    const warning = id('impose-options-warnings');
    await expect(warning).toHaveCount(0);
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    const offset = id('input-offset-y');
    await offset.hover();
    const resting = await offset.boundingBox();
    const table = id('impose-preview-light-table');
    await expect(table.locator('[data-part="registration"]')).toHaveAttribute('data-linked', '');
    await setField(page, 'input-offset-y', '9');
    await expect(warning).toContainText(/The print shift clips marks \(.*fold.*trim.*\) on the back/i);
    // A live notice must not put another stepper or preview link under a stationary pointer.
    expect(await offset.boundingBox()).toEqual(resting);
    await expect(table.locator('[data-linked]')).toHaveCount(0);
    await id('impose-options-close').click();
    await id('ribbon-impose-download').click();
    await expect(id('preflight-findings')).toContainText(/1\s*layout or binding warning/);
    await id('preflight-inspect').click();
    const inspector = id('craft-inspector-body');
    await expect(inspector).toContainText('The print shift clips marks');
    await inspector.getByRole('button', { name: 'Back ΔY' }).click();
    await expect(id('input-offset-y')).toBeInViewport({ ratio: 1 });
    await setField(page, 'input-offset-y', '0');
    await expect(warning).toHaveCount(0);
    await id('impose-options-close').click();
    await expect(inspector).toBeVisible();
    await expect(inspector).not.toContainText('The print shift clips marks');
  });

  test('repairing a hidden page releases reprints even before the canvas redraws', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page, { width: 1366, height: 768 });
    const pdf = buildSamplePdf({ pages: 8, widthMm: 12, heightMm: 38, title: 'Pocket' });
    await importPdfFromWelcome(page, 'pocket.pdf', pdf, 'Pocket');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await markPrinterChecked(page);
    await id('ribbon-tab-print').click();
    await id('ribbon-impose-options').click();
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await setField(page, 'input-creep-mm', '15');
    await expect(id('impose-options-warnings')).toContainText('Creep hides a whole page');
    await id('impose-options-close').click();
    await id('ribbon-impose-download').click();
    await expect(id('export-preflight-dialog')).toContainText('A page would be missing');
    await expect(id('export-preflight-dialog')).toContainText(/p\. \d+ · Creep hides a whole page/);
    await expect(id('preflight-download-anyway')).toHaveCount(0);
    await id('preflight-inspect').click();
    await expect(id('inspector-warning-page')).toBeVisible();
    await id('craft-inspector-body').getByRole('button', { name: 'Creep', exact: true }).click();
    await setField(page, 'input-creep-mm', '0');
    await expect(id('impose-options-warnings')).toHaveCount(0);
    await id('impose-options-close').click();
    await openSignatures(page);
    await showSignaturesView(page, 'map');
    await expect(id('status-warnings')).toHaveCount(0);
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      id('sig-dialog-download-1').click(),
    ]);
    expectValidPdfBuffer(await readDownloadBuffer(download), 300);
  });

  test('sewing stations own their clicks and stay on the sewn side through ink changes', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 768 });
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    const toggle = page.getByTestId('toggle-print-guides-dialog');
    const guide = page.getByTestId('schematic-guides');
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(guide).toHaveCount(0);
    await expect(page.getByTestId('impose-preview-caption')).not.toContainText('dashed');
    await expect(page.getByTestId('impose-preview-legend')).not.toContainText('Fold guide');
    await toggle.click();
    await expect(guide).toBeVisible();
    await toggle.click();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await page.getByTestId('impose-preview-sheet').click();
    await expect(guide).toBeVisible();
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await expect(guide).toHaveCount(0);

    const mode = page.getByTestId('select-sewing-mode');
    const stations = page.getByTestId('schematic-printed-ink').locator(':scope > i');
    await pickOption(page, 'select-sewing-mode', 'Outside spine');
    await expect(stations).toHaveCount(5);
    await expect(page.getByTestId('select-sewing-style')).toContainText('Hollow circle');
    await expect(stations.first().locator('i')).toHaveCSS('border-radius', '50%');
    await expect(stations.first().locator('i')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    await expect(stations.first()).not.toHaveAttribute('data-tick');
    await expect(page.getByTestId('impose-preview-not-to-scale')).toBeVisible();
    for (const width of [1366, 390]) {
      await page.setViewportSize({ width, height: 768 });
      await nextFrames(page);
      const centres = await stations.evaluateAll((marks) => marks.map((mark) => {
        const box = mark.getBoundingClientRect();
        const x = box.left + box.width / 2;
        const y = box.top + box.height / 2;
        return { x, y, owner: document.elementFromPoint(x, y)?.closest('[data-part]')?.getAttribute('data-part') };
      }));
      expect(centres.every((c) => c.owner === 'sewing'), JSON.stringify(centres)).toBe(true);
      await page.mouse.click(centres[2].x, centres[2].y);
      await expect(mode).toBeFocused();
    }
    await pickOption(page, 'select-sewing-mode', 'Signature centerfold');
    const face = page.getByTestId('impose-preview-sheet-face');
    await expect(face).toHaveAttribute('data-side', 'back');
    await pickOption(page, 'select-mark-tone', 'Light gray (subtle)');
    await expect(stations.first()).toHaveCSS('color', 'rgb(158, 158, 158)');
    await expect(face).toHaveAttribute('data-side', 'back');
    await page.getByTestId('impose-preview-side').click();
    await expect(stations).toHaveCount(0);
    await page.getByTestId('impose-preview-side').click();
    await expect(stations).toHaveCount(5);
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('impose-options-dialog')).toBeHidden();
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-options').click();
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await expect(face).toHaveAttribute('data-side', 'back');
    await expect(stations).toHaveCount(5);
  });

  test('all sewing stations remain reachable and clear of phone page numbers on every fold', async ({ page }) => {
    await openTutorialImpose(page, { width: 390, height: 844 });
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await pickOption(page, 'select-sewing-mode', 'All folio folds');
    const face = page.getByTestId('impose-preview-sheet-face');
    for (const [fold, count] of [['Folio', 2], ['Quarto', 4], ['Octavo', 8], ['Sextodecimo', 16]] as const) {
      // The fold is the ribbon's and Page & Paper's; the stations are drawn in Impose Options.
      await page.getByTestId('impose-options-close').click();
      await (await ribbonControl(page, 'print', 'select-impose-format')).click();
      await page.getByRole('option', { name: new RegExp(`^${fold}`) }).click();
      await (await ribbonControl(page, 'print', 'ribbon-impose-options')).click();
      await openOptionsSection(page, 'marks', 'impose-options-dialog');
      if (fold === 'Sextodecimo') {
        // A4 turns portrait for sixteen pages. On a phone its pages are too small to number,
        // so the sheet's keyboard tooltip lists them instead.
        await expect(face).toHaveAttribute('data-sheet-portrait', 'true');
        await expect(pageLabels(face)).toHaveCount(0);
        const image = face.getByRole('img');
        await image.press('Shift+Tab');
        await page.keyboard.press('Tab');
        await expect(image).toBeFocused();
        const tip = page.getByRole('tooltip');
        await expect(tip).toContainText(/^Front \d/);
        expect((await tip.innerText()).match(/\d+/g)).toHaveLength(count);
      } else {
        await expect(pageLabels(face)).toHaveCount(count);
      }
      const stations = face.getByTestId('schematic-printed-ink').locator(':scope > i');
      await expect(stations).toHaveCount(5 * count / 2);
      await nextFrames(page);
      const conflicts = await stations.evaluateAll((els) => {
        const numbers = [...document.querySelectorAll('[data-page-label]')].map((e) => e.getBoundingClientRect());
        return els.map((e) => e.getBoundingClientRect()).filter((r) => {
          const owner = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.closest('[data-part]');
          return owner?.getAttribute('data-part') !== 'sewing' ||
            numbers.some((n) => n.left < r.right && n.right > r.left && n.top < r.bottom && n.bottom > r.top);
        });
      });
      expect(conflicts, fold).toEqual([]);
    }
  });

  test('adjacent fold ticks and collation blocks each lead to their own switch at every sheet size', async ({ page }) => {
    await openTutorialImpose(page, { width: 390, height: 844 });
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    const fold = page.getByTestId('switch-fold-marks-dialog');
    const collation = page.getByTestId('switch-collation-marks-dialog');
    await fold.click();
    const ink = page.getByTestId('schematic-printed-ink');
    await expect(ink.locator('line').first()).toBeAttached();
    for (const viewport of [{ width: 390, height: 844 }, { width: 320, height: 625 }, { width: 1366, height: 768 }]) {
      await page.setViewportSize(viewport);
      await nextFrames(page);
      const measure = () => ink.evaluate((layer) => {
        const block = layer.querySelector(':scope > div')!.getBoundingClientRect();
        const tick = [...layer.querySelectorAll('line')].map((l) => l.getBoundingClientRect())
          .sort((a, b) => a.top - b.top)[0];
        const centre = (r: DOMRect) => ({ x: r.x + r.width / 2, y: r.y + r.height / 2 });
        return { block: centre(block), tick: centre(tick), gap: block.top - tick.bottom };
      });
      const { block, gap } = await measure();
      expect(gap).toBeGreaterThan(0);
      await page.mouse.click(block.x, block.y);
      await expect(collation).toBeFocused();
      // Focusing Collation can scroll the whole dialog body, including the printed marks.
      const { tick } = await measure();
      await page.mouse.click(tick.x, tick.y);
      await expect(fold).toBeFocused();
    }
  });

  test('figures label pages with numbers only, draw each sheet in its own orientation, and swap without gliding', async ({
    page,
  }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });
    // Front / Back opens on the front of the first sheet, where the book's page 1 carries its mark.
    await page.getByTestId('impose-preview-sheet').click();
    await expect(page.getByTestId('impose-preview-sheet-face')).toHaveAttribute('data-side', 'front');
    await expect(page.getByTestId('impose-preview-sheet-face').getByTestId('impose-preview-page-one')).toHaveCount(1);
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await setField(page, 'input-creep-mm', '0.6');

    // Every page in the Front/Back, Duplex and three Creep figures is labelled with its number alone.
    const views: Array<[string, string | null]> = [
      ['impose-preview-sheet', null],
      ['impose-preview-duplex', null],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-sheet'],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-stacked'],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-edge'],
    ];
    for (const [tab, view] of views) {
      await page.getByTestId(tab).click();
      if (view) await page.getByTestId(view).click();
      await expect(figure(page)).toBeVisible();
      const labels = await pageLabels(figure(page)).allTextContents();
      for (const label of labels) expect(label, `${view ?? tab}: page label`).toMatch(/^\d+$/);
    }

    // A portrait sheet is drawn standing, so its frame is the landscape frame turned; Rotate view
    // turns it back. Page & Paper turns the paper and draws the same sheet.
    const face = page.getByTestId('impose-preview-sheet-face');
    const orient = async (to: 'portrait' | 'landscape') => {
      await page.getByTestId('impose-options-close').click();
      await page.getByTestId('ribbon-impose-page-paper').click();
      await page.getByTestId(`sheet-orientation-${to}-dialog`).click();
      await expect(face).toHaveAttribute('data-sheet-portrait', String(to === 'portrait'));
    };
    await page.getByTestId('impose-preview-sheet').click();
    await expect(face).toHaveAttribute('data-sheet-portrait', 'false');
    const landscapeFrame = (await face.getAttribute('data-frame'))!;
    const [w, h] = landscapeFrame.split(' ');
    await orient('portrait');
    // The new layout swaps at once: nothing glides after an orientation change. Two frames give
    // a transition the style recalculation it needs to start, so a zero count is not luck.
    await nextFrames(page);
    const transitions = await page.getByTestId('page-paper-preview-stage').evaluate(
      (el) => el.getAnimations({ subtree: true }).filter((a) => a instanceof CSSTransition).length,
    );
    expect(transitions, 'transitions after an orientation change').toBe(0);
    await expect(face).toHaveAttribute('data-frame', `${h} ${w}`);
    await page.getByTestId('page-paper-close').click();
    await page.getByTestId('ribbon-impose-options').click();
    await page.getByTestId('impose-preview-sheet').click();
    await expect(face).toHaveAttribute('data-frame', `${h} ${w}`);
    await page.getByTestId('btn-rotate-preview').click();
    await expect(page.getByTestId('btn-rotate-preview')).toHaveAttribute('aria-pressed', 'true');
    await expect(face).toHaveAttribute('data-frame', landscapeFrame);
    await page.getByTestId('btn-rotate-preview').click();
    await expect(face).toHaveAttribute('data-frame', `${h} ${w}`);
    await orient('landscape');
    await expect(face).toHaveAttribute('data-frame', landscapeFrame);
  });

  test('solid and dotted lines in each figure and its legend stand out from what they sit on in both themes', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await setField(page, 'input-creep-mm', '0.6');
    const views: Array<[string, string | null]> = [
      ['impose-preview-creep-tab', 'impose-preview-creep-view-stacked'],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-sheet'],
      ['impose-preview-duplex', null],
    ];
    // Each line's non-text contrast against the colour painted under its top edge.
    const measure = (scope: Locator) => scope.evaluate((root) => {
      const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;
      const rgba = (css: string) => {
        ctx.clearRect(0, 0, 1, 1);
        ctx.fillStyle = css;
        ctx.fillRect(0, 0, 1, 1);
        return [...ctx.getImageData(0, 0, 1, 1).data];
      };
      const luminance = (css: string) => {
        const [r, g, b] = rgba(css).map((c) => c / 255);
        const lin = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
        return 0.2126 * lin(r!) + 0.7152 * lin(g!) + 0.0722 * lin(b!);
      };
      return [...root.querySelectorAll<HTMLElement>('*')].flatMap((el) => {
        const style = getComputedStyle(el);
        const kind = style.borderTopStyle;
        if ((kind !== 'solid' && kind !== 'dotted') || parseFloat(style.borderTopWidth) === 0) return [];
        const box = el.getBoundingClientRect();
        if (box.width < 4) return [];
        const under = document
          .elementsFromPoint(box.left + box.width / 2, box.top + parseFloat(style.borderTopWidth) / 2)
          .find((below) => below !== el && !el.contains(below) && rgba(getComputedStyle(below).backgroundColor)[3] === 255);
        if (!under) return [];
        const [hi, lo] = [luminance(style.borderTopColor), luminance(getComputedStyle(under).backgroundColor)].sort((a, b) => b - a);
        return [{ kind, contrast: (hi! + 0.05) / (lo! + 0.05) }];
      });
    });
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await expect(page.locator('html')).toHaveAttribute('data-theme', scheme);
      for (const [tab, view] of views) {
        await page.getByTestId(tab).click();
        if (view) await page.getByTestId(view).click();
        const where = `${scheme} ${view ?? tab}`;
        const legend = await measure(page.getByTestId('impose-preview-legend'));
        const drawn = await measure(figure(page));
        // The legend names exactly the line styles the figure draws.
        expect(new Set(legend.map((line) => line.kind)), where).toEqual(new Set(['solid', 'dotted']));
        expect(new Set(drawn.map((line) => line.kind)), where).toEqual(new Set(['solid', 'dotted']));
        for (const line of [...legend, ...drawn]) {
          expect(line.contrast, `${where} ${line.kind}`).toBeGreaterThanOrEqual(3);
        }
      }
    }
  });

  test('a creep change glides the blocks, and reduced motion moves them without a transition', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 }, /Quarto/);
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await page.getByTestId('impose-preview-creep-tab').click();
    const sheet = page.getByTestId('impose-preview-creep-sheet');
    await expect(sheet).toBeVisible();
    const listen = () =>
      stage(page).evaluate((el) => {
        const w = window as unknown as { __glides: number };
        w.__glides = 0;
        el.addEventListener('transitionrun', (e) => {
          if ((e as TransitionEvent).propertyName === 'transform') w.__glides += 1;
        });
      });
    const glides = () => page.evaluate(() => (window as unknown as { __glides: number }).__glides);

    await listen();
    await setField(page, 'input-creep-mm', '0.6');
    await expect.poll(glides, 'creep change glides').toBeGreaterThan(0);

    await page.emulateMedia({ reducedMotion: 'reduce' });
    await listen();
    const before = await sheet.getAttribute('data-shift-drawn');
    await setField(page, 'input-creep-mm', '2.4');
    await expect(sheet).not.toHaveAttribute('data-shift-drawn', before!);
    // `transitionrun` fires on the next style recalculation: wait for it before counting.
    await nextFrames(page);
    expect(await glides(), 'no transition under reduced motion').toBe(0);
  });

  for (const width of [1366, 1024]) {
    test(`Sextodecimo at ${width}: the corner control covers no page number`, async ({ page }) => {
      await openTutorialImpose(page, { width, height: 768 }, /Sextodecimo/);
      const corner = page.getByTestId('impose-preview-corner');
      for (const [tab, svgId] of [
        ['impose-preview-sheet', 'impose-preview-sheet-face'],
        ['impose-preview-creep-tab', 'impose-preview-creep-sheet'],
      ] as const) {
        await page.getByTestId(tab).click();
        const labels = pageLabels(page.getByTestId(svgId));
        await expect(labels).toHaveCount(16);
        const c = (await corner.boundingBox())!;
        const hits = await labels.evaluateAll(
          (els, box) =>
            els
              .map((el) => ({ label: el.textContent, r: el.getBoundingClientRect() }))
              .filter(
                ({ r }) =>
                  r.left < box.x + box.width && box.x < r.right && r.top < box.y + box.height && box.y < r.bottom,
              )
              .map(({ label }) => label),
          c,
        );
        expect(hits, `${tab}: page numbers under the corner control`).toEqual([]);
      }
    });
  }

  test('at 390 the corner control sits beside the figure, not over it', async ({ page }) => {
    await openTutorialImpose(page, { width: 390, height: 844 });
    for (const tab of ['impose-preview-sheet', 'impose-preview-creep-tab']) {
      await page.getByTestId(tab).click();
      const c = (await page.getByTestId('impose-preview-corner').boundingBox())!;
      const f = (await figure(page).boundingBox())!;
      const overlap = c.x < f.x + f.width && f.x < c.x + c.width && c.y < f.y + f.height && f.y < c.y + c.height;
      expect(overlap, `${tab}: corner control over the figure`).toBe(false);
    }
  });

  test('at 390 every word and number the Signatures figure shows measures 10 px or more and none overlap, in German', async ({
    page,
  }) => {
    // German has the longest figure words.
    await page.addInitScript(() => window.localStorage.setItem('quire.locale', 'de'));
    await openTutorialImpose(page, { width: 390, height: 844 });
    await page.getByTestId('impose-options-close').click();
    // The Signatures dialog draws the folding beside the gathering fields.
    const signatures = page.getByTestId('impose-preview-signatures');
    const expectReadable = async (sigs: number) => {
      await page.getByTestId('signatures-view-folding').click();
      await expect(signatures).toHaveAttribute('data-signatures', String(sigs));
      // The figure fits its words to the stage once it has measured it, so the sizes are polled.
      await expect.poll(async () => (await figureWords(page)).small, `${sigs} signatures: words under 10 px`).toEqual([]);
      const words = await figureWords(page);
      expect(words.count, `${sigs} signatures: words shown`).toBeGreaterThan(2);
      expect(words.overlaps, `${sigs} signatures: words over each other`).toEqual([]);
    };

    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', '10');
    await expectReadable(1);
    await setField(page, 'input-custom-signatures', '4, 4, 4, 4');
    await expectReadable(4);
    await setField(page, 'input-custom-signatures', '4, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3');
    await expectReadable(12);

    // Octavo, from the ribbon, sewn through the centerfold, with collation marks.
    await page.getByTestId('signatures-close').click();
    await (await ribbonControl(page, 'print', 'select-impose-format')).click();
    await page.getByTestId('select-impose-format-octavo').click();
    await (await ribbonControl(page, 'print', 'ribbon-impose-options')).click();
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await page.getByTestId('select-sewing-mode').click();
    await page.getByTestId('select-sewing-mode-signature_center').click();
    const collation = page.getByTestId('switch-collation-marks-dialog');
    if (!(await collation.isChecked())) await collation.click();
    await expect(collation).toBeChecked();
    await page.getByTestId('impose-options-close').click();
    await openSignatures(page, 'gatherings');
    await setField(page, 'input-custom-signatures', '2, 2, 2, 2, 2');
    await expect(signatures).toHaveAttribute('data-bifolia-per-sheet', '4');
    await expect(signatures).toHaveAttribute('data-sewing-margin', /\d/);
    await expectReadable(5);
  });

  test('at 1024 the Sheet view tools keep one row beside the view tabs in every language', async ({ page }) => {
    await openTutorialImpose(page, { width: 1024, height: 768 });
    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de']) {
      if (locale !== 'en') {
        await page.getByTestId('impose-options-close').click();
        await page.getByTestId('btn-settings').click();
        await openOptionsSection(page, 'appearance', 'settings-dialog');
        await page.getByTestId('settings-locale-select').click();
        await page.getByTestId(`settings-locale-select-${locale}`).click();
        await expect(page.locator('html')).toHaveAttribute('lang', locale);
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('settings-dialog')).toBeHidden();
        await page.getByTestId('ribbon-impose-options').click();
      }
      await page.getByTestId('impose-preview-sheet').click();
      // A signature of several sheets adds the inner sheet toggle, the widest tool set.
      await expect(page.getByTestId('impose-preview-inner-sheet')).toBeVisible();
      const tools = await page.getByTestId('impose-preview-mode').evaluate((tabs) => {
        const middle = (el: Element) => {
          const r = el.getBoundingClientRect();
          return r.top + r.height / 2;
        };
        return Array.from(document.querySelector('[data-testid="impose-preview-corner"]')!.children, (tool) => ({
          tool: tool.getAttribute('data-testid'),
          off: Math.abs(middle(tool) - middle(tabs)) > 1,
        }));
      });
      expect(tools.length, locale).toBe(4);
      expect(tools.filter(({ off }) => off), `${locale}: tools off the row of the view tabs`).toEqual([]);
    }
  });

  test('linked dimensions fit beside the page numbers without moving the paper', async ({ page }) => {
    await openTutorialImpose(page, { width: 390, height: 844 }, /Folio/);
    const id = (name: string) => page.getByTestId(name);
    const paper = id('impose-preview-paper');
    // The sheet's own sizes are Page & Paper's; the creep is Impose Options'.
    let shown = stage(page);
    let drawn = figure(page);
    const check = async (part: string, input: string) => {
      const field = id(input);
      const label = shown.locator(`[data-dim="${part}"] b`);
      await page.mouse.move(0, 0);
      await field.blur();
      await expect(label).toBeHidden();
      const before = await paper.boundingBox();
      await field.hover();
      await expect(label).toBeVisible();
      await field.focus();
      await page.mouse.move(0, 0);
      await expect(label).toBeVisible();
      expect(await paper.boundingBox(), part).toEqual(before);
      const box = (await label.boundingBox())!;
      const frame = (await shown.boundingBox())!;
      expect(box.x, part).toBeGreaterThanOrEqual(frame.x);
      expect(box.x + box.width, part).toBeLessThanOrEqual(frame.x + frame.width);
      expect(box.y, part).toBeGreaterThanOrEqual(frame.y);
      expect(box.y + box.height, part).toBeLessThanOrEqual(frame.y + frame.height);
      const pages = pageLabels(drawn);
      await expect(pages).toHaveCount(2);
      for (const pageNumber of await pages.all()) {
        const p = (await pageNumber.boundingBox())!;
        expect(p.x + p.width <= box.x || box.x + box.width <= p.x ||
          p.y + p.height <= box.y || box.y + box.height <= p.y, part).toBe(true);
      }
      await field.blur();
    };

    await id('impose-options-close').click();
    await (await ribbonControl(page, 'print', 'ribbon-impose-page-paper')).click();
    shown = id('page-paper-preview-stage');
    drawn = id('page-paper-preview').locator('[data-tab]');
    await setField(page, 'input-sheet-margin', '2');
    await check('sheet', 'select-sheet-preset-dialog');
    await check('sheetMargin', 'input-sheet-margin');
    await id('page-paper-close').click();
    await (await ribbonControl(page, 'print', 'ribbon-impose-options')).click();
    shown = stage(page);
    drawn = figure(page);
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await id('impose-preview-creep-view-sheet').click();
    await setField(page, 'input-creep-mm', '0.004');
    await check('creep', 'input-creep-mm');
  });

  test('every sheet figure draws one flat paper that no setting changes', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 }, /Octavo/);
    const paper = page.getByTestId('impose-preview-paper');
    const fills = new Set<string | null>();
    for (const [tab, view] of [
      ['impose-preview-sheet', null],
      ['impose-preview-duplex', null],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-sheet'],
      ['impose-preview-creep-tab', 'impose-preview-creep-view-stacked'],
    ] as const) {
      await page.getByTestId(tab).click();
      if (view) await page.getByTestId(view).click();
      await expect(paper).toHaveCount(1);
      fills.add(await paper.evaluate((el) => getComputedStyle(el).backgroundColor));
    }
    expect([...fills], 'paper fill per figure').toHaveLength(1);

    // Under the text blocks lies only the paper: no page areas that move or shrink with creep.
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await page.getByTestId('impose-preview-creep-view-sheet').click();
    const sheet = page.getByTestId('impose-preview-creep-sheet');
    const background = () =>
      sheet.evaluate((root) =>
        [...root.querySelectorAll('*')]
          .map((el) => ({ fill: getComputedStyle(el).backgroundColor, b: el.getBoundingClientRect() }))
          .filter(({ fill, b }) => b.width > 0 && b.height > 0 && fill !== 'transparent' && !/^rgba\(.*,\s*0\)$/.test(fill))
          .map(({ fill, b }) => [fill, ...[b.x, b.y, b.width, b.height].map(Math.round)].join()),
      );
    const before = await background();
    expect(before, 'filled shapes on the Creep Sheet').toHaveLength(1);
    await setField(page, 'input-creep-mm', '6');
    // The field hands back focus, so its linked part shows no accent while the shapes are compared.
    await page.getByTestId('input-creep-mm').blur();
    await expect
      .poll(() => sheet.locator('[data-creep-mm]').evaluateAll((els) => Math.max(...els.map((e) => Number(e.getAttribute('data-creep-mm'))))))
      .toBeGreaterThan(1);
    expect(await background()).toEqual(before);
  });

  for (const fold of ['Octavo', 'Sextodecimo']) {
    test(`${fold}: the Not to scale chip shows only while a figure draws a shift larger than life`, async ({ page }) => {
      await openTutorialImpose(page, { width: 390, height: 844 }, new RegExp(fold));
      const chip = page.getByTestId('impose-preview-not-to-scale');
      await openOptionsSection(page, 'duplex', 'impose-options-dialog');
      await page.getByTestId('impose-preview-duplex').click();
      const table = page.getByTestId('impose-preview-light-table');
      const labels = pageLabels(table);
      const readPages = async () => {
        if (fold === 'Octavo') {
          await expect(labels).toHaveCount(16);
          await expect(labels.first()).toBeVisible();
          return labels.allTextContents();
        }
        // On dense sheets the front and back numbers share a keyboard tooltip.
        await expect(labels).toHaveCount(0);
        const image = table.getByRole('img');
        await image.press('Shift+Tab');
        await page.keyboard.press('Tab');
        await expect(image).toBeFocused();
        const tip = page.getByRole('tooltip');
        await expect(tip).toContainText(/Front \d.*Back \d/);
        const numbers = (await tip.innerText()).match(/\d+/g);
        expect(numbers).toHaveLength(32);
        return numbers;
      };
      const pages = await readPages();
      await expect(chip).toHaveCount(0);
      const paperAt = async () => (await page.getByTestId('impose-preview-paper').boundingBox())!;
      const paperBefore = await paperAt();
      const offset = page.getByTestId('input-offset-x');
      const fieldBefore = await offset.boundingBox();

      await setField(page, 'input-offset-x', '1.5');
      await expect(chip).toBeVisible();
      await expect(chip).toHaveAttribute('data-q-tip', /×/);
      expect(await readPages()).toEqual(pages);
      // The chip moves nothing and covers no page number.
      expect(await paperAt(), 'paper box after the chip appears').toEqual(paperBefore);
      expect(await offset.boundingBox(), 'stepper after the chip appears').toEqual(fieldBefore);
      if (fold === 'Octavo') {
        const c = (await chip.boundingBox())!;
        const hits = await labels.evaluateAll(
          (els, box) =>
            els
              .map((el) => ({ label: el.textContent, r: el.getBoundingClientRect() }))
              .filter(
                ({ r }) => r.left < box.x + box.width && box.x < r.right && r.top < box.y + box.height && box.y < r.bottom,
              )
              .map(({ label }) => label),
          c,
        );
        expect(hits, 'page numbers under the chip').toEqual([]);
      }

      await page.getByTestId('impose-preview-sheet').click();
      await expect(page.getByTestId('impose-preview-sheet-face')).toBeVisible();
      await expect(chip).toHaveCount(0);
      await openOptionsSection(page, 'creep', 'impose-options-dialog');
      await page.getByTestId('impose-preview-creep-tab').click();
      await expect(page.getByTestId('impose-preview-creep-sheet')).toBeVisible();
      await expect(chip).toHaveCount(0);
      await setField(page, 'input-creep-mm', '0.6');
      await expect(chip).toBeVisible();
    });
  }

  test('light table: turn edge per flip edge, back offsets move the back blocks, printer mode picks the sides', async ({
    page,
  }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await page.getByTestId('impose-preview-duplex').click();
    const table = page.getByTestId('impose-preview-light-table');
    await expect(table).toHaveAttribute('data-sheet-portrait', 'false');
    const edge = page.getByTestId('impose-preview-turn-edge');
    // A new book flips on the long edge, so its landscape backs turn over the top.
    await expect(edge).toHaveAttribute('data-edge', 'top');
    await page.getByTestId('flip-edge-short-dialog').click();
    await expect(edge).toHaveAttribute('data-edge', 'left');

    // The core says which way each offset moves the back seen through the paper.
    await setField(page, 'input-offset-x', '1');
    await expect.poll(async () => (await translateOf(page, 'impose-preview-back-blocks')).x).toBeLessThan(0);
    await setField(page, 'input-offset-x', '0');
    await setField(page, 'input-offset-y', '1');
    await expect.poll(async () => (await translateOf(page, 'impose-preview-back-blocks')).y).toBeLessThan(0);

    // Stepping Back ΔX moves the back blocks along X only: the drawn Y stays where Back ΔY put it.
    // Reduced motion drops the glide, so the computed transform is the drawn one at once.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await setField(page, 'input-offset-y', '0.5');
    await setField(page, 'input-offset-y', '1');
    await expect.poll(async () => (await translateOf(page, 'impose-preview-back-blocks')).y).toBeLessThan(0);
    const drawnY = (await translateOf(page, 'impose-preview-back-blocks')).y;
    const stepX = page.getByTestId('input-offset-x');
    await stepX.focus();
    for (let i = 0; i < 8; i++) await page.keyboard.press('ArrowUp');
    await expect(stepX).toHaveValue('2');
    await expect(stepX).toBeFocused();
    await expect(table.locator('[data-linked]')).toHaveCount(0);
    await expect.poll(async () => (await translateOf(page, 'impose-preview-back-blocks')).x).toBeLessThan(0);
    expect((await translateOf(page, 'impose-preview-back-blocks')).y).toBeCloseTo(drawnY, 3);
    await setField(page, 'input-offset-x', '0');
    await setField(page, 'input-offset-y', '0');

    // A click on the turn edge takes the user to Duplex flip, scrolled into view and focused.
    const flip = page.getByTestId('select-flip-edge-dialog');
    await flip.evaluate((el) => {
      let pane = el.parentElement;
      while (pane && getComputedStyle(pane).overflowY !== 'auto') pane = pane.parentElement;
      pane?.scrollTo({ top: pane.scrollHeight });
    });
    await edge.click();
    await expect(flip.locator(':focus')).toHaveCount(1);
    await expect(flip).toBeInViewport({ ratio: 1 });

    // A field accents the figure parts that show its effect; the field itself stays plain.
    const registration = table.locator('[data-part="registration"]');
    await page.getByTestId('input-offset-x').hover();
    await expect(page.getByTestId('impose-preview-back-blocks')).toHaveAttribute('data-linked', '');
    await expect(registration).toHaveAttribute('data-linked', '');
    await expect.poll(() => outlineIn(registration, '--q-figure-accent')).toBe(true);
    await stepX.fill('0.75');
    await expect(stepX).toBeFocused();
    await expect(table.locator('[data-linked]')).toHaveCount(0);
    await stepX.press('Enter');
    await expect(table.locator('[data-linked]')).toHaveCount(0);

    // Printer mode: Fronts only draws no back layer, Backs only no front blocks.
    await pickOption(page, 'select-duplex-mode-dialog', 'Fronts only');
    await expect(table).toHaveAttribute('data-duplex-mode', 'fronts_only');
    await expect(page.getByTestId('impose-preview-back-blocks')).toHaveCount(0);
    await expect(edge).toHaveCount(0);
    await pickOption(page, 'select-duplex-mode-dialog', 'Backs only');
    await expect(table).toHaveAttribute('data-duplex-mode', 'backs_only');
    await expect(page.getByTestId('impose-preview-front-blocks')).toHaveCount(0);
    await expect(page.getByTestId('impose-preview-back-blocks')).toHaveCount(1);
    await expect(edge).toHaveCount(1);
  });

  test('light table: Image shift moves the front and back pages together, Back moves the back alone', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await page.getByTestId('impose-preview-duplex').click();
    const table = page.getByTestId('impose-preview-light-table');
    await expect(table).toBeVisible();
    // Reduced motion drops the glide, so the computed transform is the drawn one at once.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const front = () => translateOf(page, 'impose-preview-front-blocks');
    const back = () => translateOf(page, 'impose-preview-back-blocks');
    expect(await front()).toEqual({ x: 0, y: 0 });

    // An agent sets the correction by the fields' labels, as a person reads them.
    type Agent = { act(input: { steps: unknown[] }): Promise<{ ok: boolean; error?: unknown }> };
    const typed = await page.evaluate(() =>
      (window as unknown as { __quireAgent: Agent }).__quireAgent.act({
        steps: [
          { ref: 'Image shift ΔX', action: 'setValue', args: [2] },
          { ref: 'Image shift ΔY', action: 'setValue', args: [-1.5] },
        ],
      }),
    );
    expect(typed.error).toBeUndefined();
    expect(typed.ok).toBe(true);
    await expect(page.getByTestId('input-print-offset-x')).toHaveValue('2');
    await expect(page.getByTestId('input-print-offset-y')).toHaveValue('-1.5');
    // + X moves the print right and - Y moves it down; the back stays behind its front.
    await expect.poll(async () => (await front()).x).toBeGreaterThan(0);
    await expect.poll(async () => (await front()).y).toBeGreaterThan(0);
    expect(await back()).toEqual(await front());
    await expect(page.getByTestId('impose-preview-not-to-scale')).toBeVisible();

    const moved = await front();
    await setField(page, 'input-offset-x', '1');
    await expect.poll(async () => (await back()).x).toBeLessThan(moved.x);
    expect(await front()).toEqual(moved);

    // Hovering Image shift accents the front pages and the part around the whole print.
    await page.getByTestId('input-print-offset-x').hover();
    await expect(page.getByTestId('impose-preview-front-blocks')).toHaveAttribute('data-linked', '');
    await expect(page.getByTestId('impose-preview-center')).toHaveAttribute('data-linked', '');
    await expect(page.getByTestId('impose-preview-back-blocks')).not.toHaveAttribute('data-linked', '');

    for (const id of ['input-print-offset-x', 'input-print-offset-y', 'input-offset-x']) await setField(page, id, '0');
    await expect.poll(front).toEqual({ x: 0, y: 0 });
  });

  test('Signatures and Front / Back figures take the user to the setting each part shows', async ({ page }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });

    const hoverCenter = async (loc: ReturnType<Page['getByTestId']>) => {
      const box = (await loc.boundingBox())!;
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    };

    // A drawn part is a named box over what it shows. Hovering the bench around the paper outlines
    // no part; hovering a part outlines it in the paper accent, the colour a linked part takes.
    const expectHoverOutlines = async (figure: Locator, part: Locator) => {
      await expect(part).toHaveCount(1);
      await figure.hover({ position: { x: 1, y: 1 } });
      const outlined = () =>
        figure.locator('[data-part]').evaluateAll((els) =>
          els.filter((el) => getComputedStyle(el).outlineStyle !== 'none').map((el) => el.getAttribute('data-part')),
        );
      await expect.poll(outlined, 'parts outlined over the bench').toEqual([]);
      await hoverCenter(part);
      await expect.poll(() => outlineIn(part, '--q-figure-accent')).toBe(true);
      await page.mouse.move(1, 1);
    };

    // Front / Back draws one page block per placed page cell; the page cells' part lies on one of
    // them, and leads to Page & Paper, which draws the same sheet.
    await page.getByTestId('impose-options-close').click();
    await page.getByTestId('ribbon-impose-page-paper').click();
    const sheetFace = page.getByTestId('impose-preview-sheet-face');
    const pageBlocks = sheetFace.getByTestId('impose-preview-page-block');
    await expect(pageBlocks).toHaveCount(2);
    const cellsPart = sheetFace.locator('[data-part="cells"]');
    expect(await cellsPart.boundingBox(), 'page cells part over a page block').toEqual(
      await pageBlocks.last().boundingBox(),
    );
    await expectHoverOutlines(sheetFace, cellsPart);
    await page.getByTestId('page-paper-close').click();
    await page.getByTestId('ribbon-impose-options').click();

    // The creep part outlines under the pointer in all three views.
    await page.getByTestId('impose-preview-creep-tab').click();
    const creepEdge = page.getByTestId('impose-preview-creep');
    await expectHoverOutlines(creepEdge, creepEdge.locator('[data-part="creep"]'));
    await page.getByTestId('impose-preview-creep-view-stacked').click();
    const creepStacked = page.getByTestId('impose-preview-creep-stacked');
    await expectHoverOutlines(creepStacked, creepStacked.locator('[data-part="creep"]'));
    await page.getByTestId('impose-preview-creep-view-sheet').click();
    const creepSheet = page.getByTestId('impose-preview-creep-sheet');
    await expectHoverOutlines(creepSheet, creepSheet.locator('[data-part="creep"]'));

    // Signatures: hovering empty canvas does not highlight; hovering or clicking the drawn
    // signature itself highlights it and focuses Sheets per signature.
    await page.getByTestId('impose-options-close').click();
    await openSignatures(page, 'gatherings');
    await page.getByTestId('signatures-view-folding').click();
    const gatherings = page.getByTestId('impose-preview-signatures');
    await expect(gatherings).not.toHaveAttribute('data-linked', '');
    await gatherings.hover({ position: { x: 24, y: 48 } });
    await expect(gatherings).not.toHaveAttribute('data-linked', '');
    const gatheringShape = page.getByTestId('impose-preview-gathering-shape');
    await gatheringShape.hover();
    await expect(gatherings).toHaveAttribute('data-linked', '');
    await gatheringShape.click();
    await expect(page.getByTestId('input-sheets-per-sig')).toBeFocused();
    await expect(gatherings).toHaveAttribute('data-linked', '');
    await page.getByTestId('signatures-close').click();
    await page.getByTestId('ribbon-impose-options').click();

    // Staying on Folding in Impose Options: editing printed marks or fold keeps Folding active and
    // syncs live. A section opens on its own view, so Folding is picked again after each section change.
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await page.getByTestId('impose-preview-folding').click();
    await pickOption(page, 'select-mark-tone', 'Light gray (subtle)');
    await expect(gatherings).toBeVisible();
    const collationMark = page.getByTestId('impose-preview-sig-collation');
    await expect(collationMark).toHaveAttribute('fill', 'rgb(158, 158, 158)');
    await pickOption(page, 'select-sewing-mode', 'Outside spine');
    await expect(gatherings).toBeVisible();
    const kettleBefore = (await page.getByTestId('impose-preview-kettle-tail').boundingBox())!;
    await setField(page, 'input-sewing-margin', '45');
    await expect(gatherings).toBeVisible();
    await expect(gatherings).toHaveAttribute('data-sewing-margin', '45');
    const kettleAfter = (await page.getByTestId('impose-preview-kettle-tail').boundingBox())!;
    expect(kettleAfter.y, 'tail kettle stitch moves upward as head/tail margin grows').toBeLessThan(kettleBefore.y - 4);
    await setField(page, 'input-sewing-tape', '16');
    await expect(gatherings).toBeVisible();
    await expect(page.getByTestId('impose-preview-sewing-tape').first()).toBeVisible();
    // The fold is set outside Impose Options; the Folding figure follows it on reopening.
    await page.getByTestId('impose-options-close').click();
    await openTab(page, 'print');
    await page.getByTestId('select-impose-format').click();
    await page.getByTestId('select-impose-format-quarto').click();
    await page.getByTestId('ribbon-impose-options').click();
    await page.getByTestId('impose-preview-folding').click();
    await expect(gatherings).toBeVisible();
    await expect(gatherings).toHaveAttribute('data-bifolia-per-sheet', '2');
    // Even as a single-signature gathering (Quarto on tutorial book), the collation mark renders with the chosen tone.
    await expect(collationMark).toHaveAttribute('fill', 'rgb(158, 158, 158)');

    // Front / Back: a switch turned on by mouse marks its preview part while the pointer stays on
    // its row, the mark rests once the pointer leaves, and clicking the mark itself focuses the
    // switch and marks the part again.
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    await page.getByTestId('impose-preview-sheet').click();
    await page.getByTestId('switch-fold-marks-dialog').click();
    const foldMarks = page.getByTestId('schematic-printed-fold-marks');
    await expect(foldMarks).toHaveCount(1);
    await expect(foldMarks).toHaveAttribute('data-linked', '');
    await page.mouse.move(1, 1);
    await expect(foldMarks).not.toHaveAttribute('data-linked', '');
    const mark = (await foldMarks.boundingBox())!;
    await page.mouse.click(mark.x + mark.width / 2, mark.y + mark.height / 2);
    await expect(page.getByTestId('switch-fold-marks-dialog')).toBeFocused();
    await expect(foldMarks).toHaveAttribute('data-linked', '');
    await expect.poll(() => outlineIn(foldMarks, '--q-figure-accent')).toBe(true);
  });

  test('a part click marks the row it leads to even when every control there is off, until a press or focus lands outside it', async ({
    page,
  }) => {
    await openTutorialImpose(page, { width: 1366, height: 800 });
    await page.getByTestId('impose-options-close').click();
    const dialog = await openSignatures(page, 'gatherings');
    const heading = dialog.getByRole('heading').first();
    const markedRows = dialog.locator('[data-field][data-linked]');
    const gathering = page.getByTestId('impose-preview-gathering-shape');
    // Counts, from the call on, every time a row of `within` loses its mark, however briefly.
    const watchUnmarks = (within: Locator) =>
      within.evaluate((el) => {
        const w = window as unknown as { __rowUnmarks: number };
        w.__rowUnmarks = 0;
        new MutationObserver((records) => {
          for (const r of records) {
            const row = r.target as Element;
            if (row.matches('[data-field]') && r.oldValue !== null && !row.hasAttribute('data-linked')) {
              w.__rowUnmarks += 1;
            }
          }
        }).observe(el, { subtree: true, attributes: true, attributeFilter: ['data-linked'], attributeOldValue: true });
      });
    const unmarks = () => page.evaluate(() => (window as unknown as { __rowUnmarks: number }).__rowUnmarks);

    // Custom signatures turn Sheets per signature off, so the gathering part leads to a row
    // that cannot take focus.
    await setField(page, 'input-custom-signatures', '2, 3');
    await expect(page.getByTestId('input-sheets-per-sig')).toBeDisabled();
    await page.getByTestId('signatures-view-folding').click();
    await gathering.click();
    const sheetsRow = dialog.locator('[data-field="sheets_per_signature"]');
    await expect(sheetsRow).toHaveAttribute('data-linked', '');
    await expect.poll(() => outlineIn(sheetsRow, '--q-focus-ring')).toBe(true);
    const signatures = page.getByTestId('impose-preview-signatures');
    await expect(signatures).toHaveAttribute('data-linked', '');
    await expect(markedRows).toHaveCount(1);
    await expect(page.getByTestId('input-sheets-per-sig')).not.toBeFocused();

    // Pressing the same part again keeps the mark without a blink.
    await watchUnmarks(dialog);
    await gathering.click();
    await expect(sheetsRow).toHaveAttribute('data-linked', '');
    expect(await unmarks()).toBe(0);

    // A scroll keeps it: a press on the scroller itself (its scrollbar), or a touch that turns
    // into a scroll. A touch that ends as a tap outside the row ends it.
    // Move off the figure so the mouse's own hover cannot mask the end of the touch link.
    await heading.hover();
    await expect(signatures).toHaveAttribute('data-linked', '');
    await dialog.locator('[data-q-keep-scroll="options"]').dispatchEvent('pointerdown', { pointerType: 'mouse' });
    await heading.dispatchEvent('pointerdown', { pointerType: 'touch' });
    await heading.dispatchEvent('pointercancel', { pointerType: 'touch' });
    await expect(sheetsRow).toHaveAttribute('data-linked', '');
    await heading.dispatchEvent('pointerdown', { pointerType: 'touch' });
    await heading.dispatchEvent('pointerup', { pointerType: 'touch' });
    await expect(markedRows).toHaveCount(0);
    await expect(signatures).not.toHaveAttribute('data-linked', '');

    // Focus moving on outside the row ends it.
    await gathering.click();
    await expect(sheetsRow).toHaveAttribute('data-linked', '');
    await page.keyboard.press('Tab');
    await expect(markedRows).toHaveCount(0);

    // A press outside the row ends it.
    await gathering.click();
    await expect(sheetsRow).toHaveAttribute('data-linked', '');
    await heading.click();
    await expect(markedRows).toHaveCount(0);
    await expect(signatures).not.toHaveAttribute('data-linked', '');

    // A part click in Impose Options marks its own row and only that one; pressing that part
    // again keeps the mark on a row that holds focus too.
    await dialog.getByTestId('signatures-close').click();
    await page.getByTestId('ribbon-impose-options').click();
    const impose = page.getByTestId('impose-options-dialog');
    await page.getByTestId('impose-preview-duplex').click();
    const center = page.getByTestId('impose-preview-center');
    await center.click();
    const offsetRow = impose.locator('[data-field="print_offset_x_mm"]');
    await expect(offsetRow).toHaveAttribute('data-linked', '');
    await expect(impose.locator('[data-field][data-linked]')).toHaveCount(1);
    await expect(page.getByTestId('input-print-offset-x')).toBeFocused();
    await expect(offsetRow).toHaveCSS('outline-style', 'none');
    await watchUnmarks(impose);
    await center.click();
    await expect(page.getByTestId('input-print-offset-x')).toBeFocused();
    await expect(offsetRow).toHaveAttribute('data-linked', '');
    expect(await unmarks()).toBe(0);
  });
});

// U+E000 is a private-use code point: no bundled or system text font draws it, in either runtime.
const MISSING_GLYPH_EPUB = buildSampleEpub({
  title: 'Missing Mark Codex',
  chapters: 2,
  paragraphsPerChapter: 4,
  openingParagraph: 'A private mark \uE000 that no bundled font can draw.',
});

test.describe('Export preflight decides from a compile of the current state', () => {
  const EXPORTS = {
    reading: async (page: Page) => (await chooseExport(page, 'reading_pdf')).click(),
    imposed: async (page: Page) => {
      await openTab(page, 'print');
      await page.getByTestId('ribbon-impose-download').click();
    },
  } as const;

  test('a chapter heading beyond the trim stops both exports and links to its page', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 1366, height: 800 });
    const epub = buildSampleEpub({ title: 'Small Page', chapters: 1, paragraphsPerChapter: 2 });
    await importEpubFromWelcome(page, 'pocket.epub', epub, 'Small Page');
    await openPagePaper(page);
    await pickOption(page, 'select-trim-preset-dialog', 'Custom (mm)');
    await setField(page, 'input-trim-height-dialog', '105');
    await id('page-paper-close').click();
    await id('btn-more-typeset-options').click();
    await setField(page, 'input-chapter-top-space', '90');
    await page.keyboard.press('Escape');
    await expect(id('typeset-craft-dialog')).toBeHidden();
    for (const [kind, requestExport] of Object.entries(EXPORTS)) {
      await requestExport(page);
      await expect(id('export-preflight-dialog')).toContainText('Text would be cut off');
      await expect(id('export-preflight-dialog')).toContainText(/p\. \d+ · .+ crosses the trim edge/);
      await expect(id('preflight-download-anyway')).toHaveCount(0);
      if (kind === 'reading') await page.keyboard.press('Escape');
    }
    await id('preflight-inspect').click();
    await expect(id('craft-inspector-body')).toContainText('Crosses the trim edge');
    await expect(id('inspector-warning-page').first()).toBeVisible();
  });

  for (const kind of ['reading', 'imposed'] as const) {
    test(`${kind} PDF export lists missing glyphs with no compile and after a setting change`, async ({
      page,
    }) => {
      await openStudio(page, { width: 1280, height: 800 });
      await importEpubFromWelcome(page, 'missing-mark.epub', MISSING_GLYPH_EPUB, 'Missing Mark Codex');
      let downloads = 0;
      page.on('download', () => {
        downloads += 1;
      });
      const preflight = page.getByTestId('export-preflight-dialog');
      const requestExport = () => EXPORTS[kind](page);

      // Cold: Compile was never pressed, so the export compiles before it decides.
      await expect
        .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().compileState))
        .not.toBe('ready');
      await requestExport();
      await expect(preflight).toBeVisible({ timeout: 60_000 });
      await expect(page.getByTestId('preflight-findings')).toContainText(/1\s*layout or binding warning/);
      await expect(preflight).toHaveAccessibleDescription(
        kind === 'reading' ? /^Reading PDF, \d+ pp$/ : /^Print Sheets PDF, \d+ sheets?$/,
      );
      await expect(page.getByTestId('preflight-choices')).toContainText(
        // A new book's page fits A4 Folio; the check names the printed size alone.
        kind === 'reading' ? /^Page size148\.5\s×\s210\smm$/ : /297\s×\s210\smm/,
      );
      await page.keyboard.press('Escape');
      await expect(preflight).toBeHidden();

      // Stale: a setting change after that compile makes the export compile again.
      await openTab(page, 'design');
      const fontSize = page.getByTestId('input-font-size');
      await fontSize.fill('12.5');
      await fontSize.press('Enter');
      if (kind === 'imposed') {
        // The Sheets view rebuilds by itself after the edit and disables the export meanwhile.
        await openTab(page, 'print');
        await expect(page.getByTestId('ribbon-impose-view')).toHaveAttribute('data-q-tip', 'Up to date', { timeout: 60_000 });
      }
      await requestExport();
      await expect(preflight).toBeVisible({ timeout: 60_000 });
      await expect(page.getByTestId('preflight-findings')).toContainText(/1\s*layout or binding warning/);
      expect(downloads, 'no download starts before the preflight is answered').toBe(0);

      const [download] = await Promise.all([
        page.waitForEvent('download'),
        page.getByTestId('preflight-download-anyway').click(),
      ]);
      expectValidPdfBuffer(await readDownloadBuffer(download));
    });
  }
});

for (const width of [390, 1366]) {
  test(`inspecting a signature download reveals the warnings without a dialog above them at ${width}px`, async ({ page }) => {
    await openStudio(page, { width, height: 844 });
    await importEpubFromWelcome(page, 'missing-mark.epub', MISSING_GLYPH_EPUB, 'Missing Mark Codex');
    await openTab(page, 'print');
    await page.getByTestId('ribbon-signatures-map').click();
    await showSignaturesView(page, 'map');
    await page.getByTestId('sig-dialog-download-1').click();
    const preflight = page.getByTestId('export-preflight-dialog');
    await expect(preflight).toHaveAccessibleDescription(/Signature 1 PDF.*sheets?/);
    await expect(preflight).toContainText('Signature and book');
    await page.getByTestId('preflight-inspect').click();
    await expect(preflight).toBeHidden();
    await expect(page.getByTestId('signatures-dialog')).toBeHidden();
    await expect(page.getByTestId('impose-options-dialog')).toBeHidden();
    const warning = page.locator('[data-testid^="inspector-warning-"]').filter({ hasText: 'U+E000' })
      .getByRole('note');
    await expect(warning).toBeInViewport();
    await warning.click({ trial: true });
  });
}

test.describe('Export preflight says an unsaved text draft is left out of the PDF', () => {
  test.use({ locale: 'de' });

  test('a draft typed in Text view shows the note in the Reading PDF preflight until it is saved', async ({
    page,
  }) => {
    const de = JSON.parse(
      readFileSync(new URL('../src/i18n/locales/de.json', import.meta.url), 'utf8'),
    ) as Record<string, string>;
    const draftNote = de['edit.unsavedDraftsExcluded.one'].replace('{count}', '1');
    // The narrowest docked width in the longest locale, where the note would clip first.
    await openStudio(page, { width: 760, height: 700 });
    await importEpubFromWelcome(page, 'missing-mark.epub', MISSING_GLYPH_EPUB, 'Missing Mark Codex');
    const preflight = page.getByTestId('export-preflight-dialog');
    const note = page.getByTestId('export-preflight-drafts-note');
    const requestReadingPdf = async () => {
      await (await chooseExport(page, 'reading_pdf')).click();
      await expect(preflight).toBeVisible({ timeout: 60_000 });
    };

    await page.getByTestId('view-mode-edit').click();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const editor = page.locator('[data-testid^="block-editor-"]').first();
    await editor.fill(`${await editor.inputValue()} DRAFTONLY`);
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount))
      .toBe(1);

    await requestReadingPdf();
    await expect(note).toHaveText(draftNote);
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls, 'clipped controls').toEqual([]);
    expect(audit.horizontalOverflows, 'horizontal overflows').toEqual([]);
    expect(audit.occludedControls, 'occluded controls').toEqual([]);
    expect(audit.contrastIssues, 'contrast issues').toEqual([]);
    expect(audit.runtimeErrors, 'runtime errors').toEqual([]);
    const [noteBox, dialogBox] = await Promise.all([note.boundingBox(), preflight.boundingBox()]);
    expect(noteBox && dialogBox).toBeTruthy();
    expect(noteBox!.x).toBeGreaterThanOrEqual(dialogBox!.x);
    expect(noteBox!.x + noteBox!.width).toBeLessThanOrEqual(dialogBox!.x + dialogBox!.width);
    expect(await note.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await page.keyboard.press('Escape');
    await expect(preflight).toBeHidden();

    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount))
      .toBe(0);
    // The missing glyph still opens the preflight; the draft note is gone with the draft.
    await requestReadingPdf();
    await expect(page.getByTestId('preflight-findings')).toContainText(de['preflight.gistLayout.one']);
    await expect(note).toHaveCount(0);
  });
});

const DRAFT_LEDGER_EPUB = buildSampleEpub({
  title: 'Draft Ledger',
  chapters: 2,
  paragraphsPerChapter: 4,
});

test.describe('Signatures map says an unsaved text draft is left out of its downloads', () => {
  test.use({ locale: 'de' });

  test('a draft typed in Text view shows the note in the Signatures map above both downloads', async ({
    page,
  }) => {
    const de = JSON.parse(
      readFileSync(new URL('../src/i18n/locales/de.json', import.meta.url), 'utf8'),
    ) as Record<string, string>;
    const draftNote = de['edit.unsavedDraftsExcluded.one'].replace('{count}', '1');
    // The narrowest docked width in the longest locale, where the note would clip first.
    await openStudio(page, { width: 760, height: 700 });
    await importEpubFromWelcome(page, 'draft-ledger.epub', DRAFT_LEDGER_EPUB, 'Draft Ledger');

    await page.getByTestId('view-mode-edit').click();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const editor = page.locator('[data-testid^="block-editor-"]').first();
    await editor.fill(`${await editor.inputValue()} DRAFTONLY`);
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount))
      .toBe(1);

    await openTab(page, 'print');
    await page.getByTestId('ribbon-signatures-map').click();
    const sigDialog = page.getByTestId('signatures-dialog');
    const note = page.getByTestId('signatures-map-drafts-note');
    await expect(sigDialog).toBeVisible();
    await showSignaturesView(page, 'map');
    await expect(page.getByTestId('sig-dialog-row-1')).toBeVisible();
    await expect(note).toHaveText(draftNote);
    await expect(note).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId('btn-download-all-sigs-zip')).toBeVisible();
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls, 'clipped controls').toEqual([]);
    expect(audit.horizontalOverflows, 'horizontal overflows').toEqual([]);
    expect(audit.occludedControls, 'occluded controls').toEqual([]);
    expect(audit.contrastIssues, 'contrast issues').toEqual([]);
    expect(audit.runtimeErrors, 'runtime errors').toEqual([]);
    const [noteBox, dialogBox] = await Promise.all([note.boundingBox(), sigDialog.boundingBox()]);
    expect(noteBox && dialogBox).toBeTruthy();
    expect(noteBox!.x).toBeGreaterThanOrEqual(dialogBox!.x);
    expect(noteBox!.x + noteBox!.width).toBeLessThanOrEqual(dialogBox!.x + dialogBox!.width);
    expect(await note.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  });
});
