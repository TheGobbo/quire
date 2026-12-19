import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openOptionsSection, openPagePaper, openStudio } from './helpers';

/**
 * A new book's page fits the paper and fold. A fold change turns the sheet to keep the book's
 * shape, refits the page and carries the margins at their share of the page, in one undo step.
 * Paper & Fit's reset returns the paper and page, and Margins' reset the margins, each to the
 * defaults in one undo step.
 *
 * The default sheet margin is 0, so on A4 the Fit page is the fold cell: Folio 148.5 × 210 mm on
 * a landscape sheet, Quarto 105 × 148.5 mm on a portrait one.
 */

const SAMPLE_EPUB = buildSampleEpub();
const MARGINS = ['inner', 'outer', 'top', 'bottom'] as const;
const marginField = (page: Page, side: (typeof MARGINS)[number]) =>
  page.getByTestId(`input-margin-${side}-dialog`);
const FOLIO_PAGE = 'Fit paper & fold · 148.5 × 210 mm';
const QUARTO_PAGE = 'Fit paper & fold · 105 × 148.5 mm';

async function openBook(page: Page) {
  await openStudio(page, { width: 1366, height: 860 });
  await importEpubFromWelcome(page, 'fit.epub', SAMPLE_EPUB, 'The Bindery Chronicles');
}

/** Page & Paper shows the paper and page under Paper & Fit and the margins under Margins. */
const section = (page: Page, id: 'paper' | 'margins') => openOptionsSection(page, id, 'page-paper-dialog');

async function closePagePaper(page: Page) {
  await page.getByTestId('page-paper-close').click();
  await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
}

async function typeMargin(page: Page, side: (typeof MARGINS)[number], mm: string) {
  const field = marginField(page, side);
  await field.fill(mm);
  await field.press('Enter');
  await expect(field).toHaveValue(mm);
}

/** Types 37 mm into all four margins on the Fit Folio page, as the owner did. */
async function setMarginsOnFolio(page: Page) {
  await openPagePaper(page);
  await section(page, 'paper');
  await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(FOLIO_PAGE);
  await expect(page.getByTestId('sheet-orientation-landscape-dialog')).toHaveAttribute('aria-checked', 'true');
  await section(page, 'margins');
  for (const side of MARGINS) await typeMargin(page, side, '37');
  await closePagePaper(page);
}

async function pickRibbonFold(page: Page, fold: RegExp) {
  await page.getByTestId('ribbon-tab-impose').click();
  const select = page.getByTestId('select-impose-format');
  await select.click();
  await page.getByRole('option', { name: fold }).click();
  await expect(select).toContainText(fold);
}

async function readMargins(page: Page) {
  const read = async (side: (typeof MARGINS)[number]) => Number(await marginField(page, side).inputValue());
  return { inner: await read('inner'), outer: await read('outer'), top: await read('top'), bottom: await read('bottom') };
}

async function expectFolioWith37(page: Page) {
  await openPagePaper(page);
  await section(page, 'paper');
  await expect(page.getByTestId('select-impose-format-dialog')).toContainText('Folio');
  await expect(page.getByTestId('sheet-orientation-landscape-dialog')).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(FOLIO_PAGE);
  await section(page, 'margins');
  for (const side of MARGINS) await expect(marginField(page, side)).toHaveValue('37');
}

test.describe('Fit paper & fold through a fold change', () => {
  test('a fold change turns the sheet, refits the page, keeps the margin shares and comes back exact', async ({
    page,
  }) => {
    await openBook(page);
    await setMarginsOnFolio(page);

    await pickRibbonFold(page, /Quarto/);
    await expect(page.getByTestId('toast-stack')).toContainText('Margins keep their share.');
    await expect(page.getByTestId('toast-danger')).toHaveCount(0);

    await openPagePaper(page);
    await section(page, 'paper');
    await expect(page.getByTestId('sheet-orientation-portrait-dialog')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(QUARTO_PAGE);
    await section(page, 'margins');
    await expect(marginField(page, 'inner')).not.toHaveValue('37');
    const m = await readMargins(page);
    // Each margin keeps its share of its page side: 37 / 148.5 of 105 and 37 / 210 of 148.5.
    for (const mm of Object.values(m)) {
      expect(mm).toBeLessThan(37);
      expect(mm).toBeCloseTo((37 * 105) / 148.5, 0);
    }
    expect(105 - m.inner - m.outer).toBeGreaterThanOrEqual(20);
    expect(148.5 - m.top - m.bottom).toBeGreaterThanOrEqual(20);

    // Back to Folio from the dialog: the margins typed on Folio return exactly.
    await section(page, 'paper');
    await page.getByTestId('select-impose-format-dialog').click();
    await page.getByTestId('select-impose-format-dialog-folio').click();
    await expect(page.getByTestId('sheet-orientation-landscape-dialog')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(FOLIO_PAGE);
    await section(page, 'margins');
    for (const side of MARGINS) await expect(marginField(page, side)).toHaveValue('37');
    await expect(page.getByTestId('toast-danger')).toHaveCount(0);
  });

  test('one Undo takes back a whole fold change', async ({ page }) => {
    await openBook(page);
    await setMarginsOnFolio(page);
    await pickRibbonFold(page, /Quarto/);
    await expect(page.getByTestId('sheet-orientation-portrait')).toHaveAttribute('aria-checked', 'true');

    await page.getByTestId('btn-undo').click();
    await expect(page.getByTestId('select-impose-format')).toContainText('Folio');
    await expectFolioWith37(page);
  });

  test('Paper & Fit and Margins each reset to the defaults alone, and Undo brings each edit back', async ({
    page,
  }) => {
    await openBook(page);
    await openPagePaper(page);
    const reset = page.getByTestId('page-paper-reset');
    const sheet = page.getByTestId('select-sheet-preset-dialog');
    await section(page, 'margins');
    const defaults = await readMargins(page);
    await section(page, 'paper');
    await expect(sheet).toContainText('A4');
    await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(FOLIO_PAGE);

    await sheet.click();
    await page.getByRole('option', { name: /^Letter/ }).click();
    await expect(sheet).toContainText('Letter');
    await expect(page.getByTestId('select-trim-preset-dialog')).not.toContainText(FOLIO_PAGE);
    await section(page, 'margins');
    await typeMargin(page, 'top', '30');

    await section(page, 'paper');
    await expect(reset).toHaveText('Reset Paper & Fit');
    await expect(reset).toBeEnabled();
    await reset.click();
    await expect(reset).toBeDisabled();
    await expect(sheet).toContainText('A4');
    await expect(page.getByTestId('select-trim-preset-dialog')).toContainText(FOLIO_PAGE);

    // The margins kept their edit through the paper's reset, and reset on their own.
    await section(page, 'margins');
    await expect(reset).toHaveText('Reset Margins');
    await expect(reset).toBeEnabled();
    await reset.click();
    await expect(reset).toBeDisabled();
    expect(await readMargins(page)).toEqual(defaults);
    await section(page, 'paper');
    await expect(sheet).toContainText('A4');
    await closePagePaper(page);

    // Each reset was its own undo step.
    await page.getByTestId('btn-undo').click();
    await page.getByTestId('btn-undo').click();
    await openPagePaper(page);
    await section(page, 'paper');
    await expect(sheet).toContainText('Letter');
    await section(page, 'margins');
    await expect(marginField(page, 'top')).toHaveValue('30');
  });

  test('a margin with no room left names the margins, not a range', async ({ page }) => {
    await openBook(page);
    await openPagePaper(page);
    await section(page, 'margins');
    const inner = marginField(page, 'inner');
    const before = await inner.inputValue();
    await inner.fill('140');
    await inner.press('Enter');
    const error = page.getByTestId('toast-danger');
    await expect(error).toContainText('leave no room for text on a 148.5 mm page');
    await expect(error).not.toContainText('out of range');
    await expect(inner).toHaveValue(before);
  });
});
