import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio } from './helpers';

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
  test('label line, title type, accent ink, running heads, and lead-in drive the live preview and reset cleanly', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const dialog = page.getByTestId('typeset-craft-dialog');
    await expect(dialog).toBeVisible();
    const heading = page.getByTestId('book-preview-chapter-heading');
    const headingText = heading.locator('text');

    // Label line: off disables its text in place; a labeled mode prints the derived label.
    await expect(page.getByTestId('input-chapter-label-text')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-label-text')).toBeVisible();
    // A title alone leaves the gap nothing to space, and says so in place.
    await expect(page.getByTestId('input-chapter-ornament-gap')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-ornament-gap')).toBeVisible();
    await pickNth(page, 'select-chapter-label-mode', 4);
    await expect(headingText.first()).toHaveText('CHAPTER XII');
    await expect(page.getByTestId('input-chapter-ornament-gap')).toBeEnabled();
    await expect(page.getByTestId('book-opt-reason-ornament-gap')).toHaveCount(0);
    const labelText = page.getByTestId('input-chapter-label-text');
    await expect(labelText).toBeEnabled();
    await expect(labelText).toHaveAttribute('maxlength', /^[1-9]\d*$/);
    await labelText.fill('Book');
    await labelText.press('Enter');
    await expect(headingText.first()).toHaveText('BOOK XII');
    await expect(page.getByTestId('select-chapter-label-mode')).toContainText('Book XII');

    // Title size and case reach the printed title.
    const title = headingText.nth(1);
    const sizeBefore = Number(await title.getAttribute('font-size'));
    await setNumber(page, 'input-chapter-title-size', '30');
    await expect.poll(async () => Number(await title.getAttribute('font-size'))).toBeGreaterThan(sizeBefore * 1.5);
    await page.getByTestId('case-chapter-title-uppercase').click();
    await expect(title).toHaveText(/^[^a-z]+$/);

    // Accent ink: black keeps the targets off; a swatch inks the heading; a malformed hex is refused.
    await expect(page.getByTestId('chip-accent-headings')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-accent-targets')).toBeVisible();
    await page.getByTestId('accent-swatch-venetianRed').click();
    await expect(page.getByTestId('chip-accent-headings')).toHaveAttribute('aria-pressed', 'true');
    await expect(title).toHaveAttribute('fill', '#8B2626');
    // Arrow keys move through the swatches as one radio group.
    await page.getByTestId('accent-swatch-venetianRed').press('ArrowRight');
    await expect(page.getByTestId('accent-swatch-rubricCrimson')).toBeFocused();
    await expect(page.getByTestId('accent-swatch-rubricCrimson')).toHaveAttribute('aria-checked', 'true');
    await expect(title).toHaveAttribute('fill', '#9E1B1B');
    await page.getByTestId('accent-swatch-rubricCrimson').press('ArrowUp');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('tabindex', '0');
    await expect(title).toHaveAttribute('fill', '#8B2626');
    const custom = page.getByTestId('input-accent-custom');
    await custom.fill('#12zz');
    await custom.press('Enter');
    await expect(page.getByTestId('accent-custom-error')).toHaveText('Use a 6-digit hex color such as #8B2626');
    await expect(title).toHaveAttribute('fill', '#8B2626');
    await custom.fill('7a1f5c');
    await custom.press('Enter');
    await expect(page.getByTestId('accent-custom-error')).toHaveCount(0);
    await expect(title).toHaveAttribute('fill', '#7A1F5C');
    await expect(page.getByTestId('accent-ink-name')).toHaveText('Custom');
    await page.getByTestId('chip-accent-headings').click();
    await expect(title).not.toHaveAttribute('fill', '#7A1F5C');

    // Hovering a chip whose parts print on the other view outlines that view's tab.
    await page.getByTestId('chip-accent-running-head').hover();
    await expect(page.getByTestId('book-preview-body')).toHaveAttribute('data-linked-offview', '');

    // Running heads: the style group turns off in place with the Headers switch.
    await page.getByTestId('book-preview-body').click();
    await expect(page.getByTestId('book-preview-running-header-right')).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('select-running-head-recto')).toBeDisabled();
    await expect(page.getByTestId('book-opt-reason-running-head')).toBeVisible();
    await expect(page.getByTestId('book-preview-running-header-right')).toHaveCount(0);
    await page.getByTestId('switch-headers').click();
    await pickNth(page, 'select-running-head-recto', 2);
    await expect(page.getByTestId('book-preview-running-header-right')).toContainText('Chapter Craft');

    // Lead-in: words mode styles exactly that many opening words.
    await page.getByTestId('book-preview-chapter').click();
    await expect(page.getByTestId('input-lead-in-words')).toBeDisabled();
    await pickNth(page, 'select-lead-in', 2);
    await expect(page.getByTestId('input-lead-in-words')).toBeEnabled();
    await setNumber(page, 'input-lead-in-words', '3');
    const leadWords = page.locator('[data-testid="book-preview-opening-group"] tspan[font-variant="small-caps"]');
    await expect(leadWords).toHaveCount(3);

    await expectAuditClean(page);

    // Reset Defaults clears every craft setting back to the core defaults.
    await page.getByTestId('book-options-reset').click();
    await expect(page.getByTestId('select-chapter-label-mode')).toContainText('Off');
    await expect(headingText).toHaveCount(1);
    await expect(page.getByTestId('accent-swatch-none')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('input-chapter-title-size')).toHaveValue('15');
    await expect(page.getByTestId('input-lead-in-words')).toBeDisabled();
    await expect(leadWords).toHaveCount(0);
  });
});
