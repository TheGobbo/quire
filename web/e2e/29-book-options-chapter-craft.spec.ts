import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openOptionsSection, openStudio } from './helpers';

const CRAFT_EPUB = buildSampleEpub({ title: 'Chapter Craft', chapters: 3, paragraphsPerChapter: 6 });

interface AuditReport {
  clippedControls: unknown[];
  horizontalOverflows: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  runtimeErrors: string[];
}

async function pickNth(page: Page, testId: string, index: number) {
  await page.getByTestId(testId).click();
  await page.getByRole('option').nth(index).click();
}

async function setNumber(page: Page, testId: string, value: string) {
  const input = page.getByTestId(testId);
  await input.fill(value);
  await input.press('Enter');
}

async function expectAuditClean(page: Page) {
  const dismiss = page.locator('[data-testid="toast-stack"] button').last();
  for (let i = 0; i < 6 && (await dismiss.isVisible().catch(() => false)); i++) await dismiss.click();
  const audit = await page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );
  expect(audit.clippedControls, 'clipped controls').toEqual([]);
  expect(audit.horizontalOverflows, 'horizontal overflows').toEqual([]);
  expect(audit.occludedControls, 'occluded controls').toEqual([]);
  expect(audit.contrastIssues, 'contrast issues').toEqual([]);
  expect(audit.runtimeErrors, 'runtime errors').toEqual([]);
}

test.describe('Book Options chapter craft', () => {
  test('label line, title type, accent ink, running heads, and lead-in drive the schematic preview and reset cleanly', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const dialog = page.getByTestId('typeset-craft-dialog');
    await expect(dialog).toBeVisible();

    // Reset Defaults starts disabled when every craft setting is at its core default.
    await expect(page.getByTestId('book-options-reset')).toBeDisabled();

    // Section 1 (Chapter Opener): label line, gap, and title type drive the Chapter diagram.
    const labelEl = page.getByTestId('book-preview-chapter-label');
    const titleEl = page.getByTestId('book-preview-chapter-title');
    await expect(page.getByTestId('input-chapter-label-text')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-label-text')).toBeVisible();
    await expect(page.getByTestId('input-chapter-ornament-gap')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-ornament-gap')).toBeVisible();
    await pickNth(page, 'select-chapter-label-mode', 4);
    await expect(labelEl).toHaveText('CHAPTER XII');
    await expect(page.getByTestId('input-chapter-ornament-gap')).toBeEnabled();
    await expect(page.getByTestId('book-opt-reason-ornament-gap')).toHaveCount(0);
    const labelText = page.getByTestId('input-chapter-label-text');
    await expect(labelText).toBeEnabled();
    await expect(labelText).toHaveAttribute('maxlength', /^[1-9]\d*$/);
    await labelText.fill('Book');
    await labelText.press('Enter');
    await expect(labelEl).toHaveText('BOOK XII');
    await expect(page.getByTestId('select-chapter-label-mode')).toContainText('Book XII');

    // Title size and case reach the printed schematic title.
    const sizeBefore = Number(await titleEl.getAttribute('data-size-px'));
    await setNumber(page, 'input-chapter-title-size', '30');
    await expect
      .poll(async () => Number(await titleEl.getAttribute('data-size-px')))
      .toBeGreaterThan(sizeBefore);
    await page.getByTestId('case-chapter-title-uppercase').click();
    await expect(titleEl).toHaveText(/^[^a-z]+$/);

    // Section 2 (Accent Ink): black keeps targets off; swatch inks title; malformed hex refused.
    await openOptionsSection(page, 'accent');
    await expect(page.getByTestId('chip-accent-headings')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-accent-targets')).toBeVisible();
    await page.getByTestId('accent-swatch-venetianRed').click();
    await expect(page.getByTestId('chip-accent-headings')).toHaveAttribute('aria-pressed', 'true');
    await expect(titleEl).toHaveAttribute('data-ink', '#8B2626');
    // Arrow keys move through the swatches as one radio group.
    await page.getByTestId('accent-swatch-venetianRed').press('ArrowRight');
    await expect(page.getByTestId('accent-swatch-rubricCrimson')).toBeFocused();
    await expect(page.getByTestId('accent-swatch-rubricCrimson')).toHaveAttribute('aria-checked', 'true');
    await expect(titleEl).toHaveAttribute('data-ink', '#9E1B1B');
    await page.getByTestId('accent-swatch-rubricCrimson').press('ArrowUp');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('tabindex', '0');
    await expect(titleEl).toHaveAttribute('data-ink', '#8B2626');
    const custom = page.getByTestId('input-accent-custom');
    await custom.fill('#12zz');
    await custom.press('Enter');
    await expect(page.getByTestId('accent-custom-error')).toHaveText('Use a 6-digit hex color such as #8B2626');
    await expect(titleEl).toHaveAttribute('data-ink', '#8B2626');
    await custom.fill('7a1f5c');
    await custom.press('Enter');
    await expect(page.getByTestId('accent-custom-error')).toHaveCount(0);
    await expect(titleEl).toHaveAttribute('data-ink', '#7A1F5C');
    await expect(page.getByTestId('accent-ink-name')).toHaveText('Custom');
    // The custom disc's colour picker commits through the same core check as the typed hex.
    await page.getByTestId('accent-custom-picker').fill('#336699');
    await expect(titleEl).toHaveAttribute('data-ink', '#336699');
    await expect(custom).toHaveValue('#336699');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('aria-checked', 'false');
    await page.getByTestId('chip-accent-headings').click();
    await expect(titleEl).toHaveAttribute('data-ink', 'black');

    // Hovering a chip whose parts print on another view outlines its tab without changing the view.
    await page.getByTestId('chip-accent-running-head').hover();
    await expect(page.getByTestId('book-preview-body')).toHaveAttribute('data-linked-offview', '');
    await expect(page.getByTestId('book-options-preview')).toHaveAttribute('data-view', 'chapter');

    // Section 3 (Running Heads & Page Numbers): switching section moves preview to Body Spread.
    await openOptionsSection(page, 'heads');
    await expect(page.getByTestId('book-options-preview')).toHaveAttribute('data-view', 'body');
    await expect(page.getByTestId('book-preview-running-header-right')).toBeVisible();
    await expect(page.getByTestId('toggle-running-head-italic')).toHaveAttribute('role', 'switch');
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('select-running-head-recto')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-running-head')).toBeVisible();
    await expect(page.getByTestId('book-preview-running-header-right')).toHaveCount(0);
    await page.getByTestId('switch-headers').click();
    await pickNth(page, 'select-running-head-recto', 2);
    await expect(page.getByTestId('book-preview-running-header-right')).toContainText('Chapter Craft');

    // Section 4 (Chapter Openings & Breaks): switching section moves preview back to Chapter.
    await openOptionsSection(page, 'openings');
    await expect(page.getByTestId('book-options-preview')).toHaveAttribute('data-view', 'chapter');
    await expect(page.getByTestId('input-lead-in-words')).toBeDisabled();
    await pickNth(page, 'select-lead-in', 2);
    await expect(page.getByTestId('input-lead-in-words')).toBeEnabled();
    await setNumber(page, 'input-lead-in-words', '3');
    const leadIn = page.getByTestId('book-preview-lead-in');
    await expect(leadIn).toHaveAttribute('data-lead-mode', 'words');
    await expect(leadIn).toHaveAttribute('data-lead-style', 'small_caps');
    await expect(leadIn).toHaveAttribute('data-lead-words', '3');

    await expectAuditClean(page);

    // Reset Defaults clears every craft setting back to core defaults, disables itself, and hands focus to Close.
    const resetBtn = page.getByTestId('book-options-reset');
    await expect(resetBtn).toBeEnabled();
    await resetBtn.click();
    await expect(resetBtn).toBeDisabled();
    await expect(page.getByTestId('book-options-close')).toBeFocused();
    await expect(page.getByTestId('input-lead-in-words')).toBeDisabled();
    await expect(leadIn).toHaveCount(0);

    await openOptionsSection(page, 'opener');
    await expect(page.getByTestId('select-chapter-label-mode')).toContainText('Off');
    await expect(labelEl).toHaveCount(0);
    await expect(page.getByTestId('input-chapter-title-size')).toHaveValue('15');

    await openOptionsSection(page, 'accent');
    await expect(page.getByTestId('accent-swatch-none')).toHaveAttribute('aria-checked', 'true');
  });
});
