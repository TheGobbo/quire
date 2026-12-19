import { expect, type Page, test } from './test';
import {
  buildPandocNavEpub,
  buildSampleEpub,
  buildSamplePdf,
  PREFORMATTED_MARKDOWN,
} from './fixtures';
import {
  chooseExport,
  expectValidPdfBuffer,
  importEpubFromWelcome,
  markPrinterChecked,
  openOptionsSection,
  openStudio,
  readDownloadBuffer,
} from './helpers';

const CODE_LINES = [
  'def fold(sheets):',
  '    for sheet in sheets:',
  '        crease(sheet,  2)',
  '',
  '    return  sheets',
];

async function importMarkdown(page: Page) {
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'code-and-verse.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from(PREFORMATTED_MARKDOWN, 'utf8'),
  });
  await expect(page.getByTestId('project-title')).toHaveText('code-and-verse', { timeout: 30_000 });
}

async function openTextView(page: Page) {
  await page.getByTestId('view-mode-edit').click();
  await expect(page.getByTestId('text-edit-view')).toBeVisible();
  const card = page.locator('[data-block-kind="preformatted"]');
  await expect(card).toHaveCount(1);
  return card;
}

async function auditClean(page: Page, where: string) {
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const a = window.__quireAgent.auditLayout();
          return {
            clipped: a.clippedControls,
            overflow: a.horizontalOverflows,
            overlap: a.overlappingControls,
            contrast: a.contrastIssues,
            occluded: a.occludedControls,
            errors: a.runtimeErrors,
          };
        }),
      { message: where },
    )
    .toEqual({ clipped: [], overflow: [], overlap: [], contrast: [], occluded: [], errors: [] });
}

async function setTheme(page: Page, theme: 'light' | 'dark') {
  const current = await page.evaluate(() => document.documentElement.dataset.theme);
  if (current !== theme) {
    await page.getByTestId('btn-theme-toggle').click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
  }
}

test.describe('Preformatted text keeps its spaces and line breaks', () => {
  test('a fenced listing shows in monospace with its indentation, and an edit keeps every other line', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importMarkdown(page);
    const card = await openTextView(page);

    const prose = card.locator('[data-testid^="block-prose-"]');
    await expect.poll(() => prose.evaluate((el) => (el as HTMLElement).innerText)).toBe(
      CODE_LINES.join('\n'),
    );
    const style = await prose.evaluate((el) => {
      const cs = getComputedStyle(el);
      return { whiteSpace: cs.whiteSpace, font: cs.fontFamily };
    });
    expect(style.whiteSpace).toBe('pre-wrap');
    expect(style.font).toMatch(/mono/i);

    // The verse paragraph stays a paragraph with its hard line breaks.
    const verse = page
      .locator('[data-block-kind="paragraph"]')
      .filter({ hasText: 'Full fathom five' });
    await expect(verse.locator('br')).toHaveCount(2);

    // The editor shows lines as newlines, without format or alignment switches.
    await prose.click();
    const editor = card.locator('[data-testid^="block-editor-"]');
    await expect(editor).toHaveValue(CODE_LINES.join('\n'));
    await expect(card.locator('[data-testid^="block-format-plain-"]')).toHaveCount(0);
    await expect(card.locator('[data-testid^="block-align-"]')).toHaveCount(0);

    const edited = [...CODE_LINES];
    edited[2] = '        crease(sheet,  4)';
    edited.splice(3, 0, '        press(sheet)');
    await editor.fill(edited.join('\n'));
    await card.locator('[data-testid^="save-block-"]').click();
    await expect(editor).toHaveCount(0);
    await expect.poll(() => prose.evaluate((el) => (el as HTMLElement).innerText)).toBe(
      edited.join('\n'),
    );

    // Reading the block back from the core gives the same text, byte for byte.
    await prose.click();
    await expect(editor).toHaveValue(edited.join('\n'));

    // Code with `<` and `&` shows, edits, and saves as typed: no entities, no tag errors.
    const cSource = ['#include <stdio.h>', '', 'int main(void) {', '    if (a < b && c)', '        return 1;', '}'];
    await editor.fill(cSource.join('\n'));
    await card.locator('[data-testid^="save-block-"]').click();
    await expect(editor).toHaveCount(0);
    await expect(card.locator('[data-testid^="block-error-"]')).toHaveCount(0);
    await expect.poll(() => prose.evaluate((el) => (el as HTMLElement).innerText)).toBe(
      cSource.join('\n'),
    );
    await prose.click();
    await expect(editor).toHaveValue(cSource.join('\n'));
    await card.locator('[data-testid^="cancel-block-"]').click();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    const telemetry = await page.evaluate(() => window.__quireAgent.waitForCompile(60_000));
    expect(telemetry.compileState).toBe('ready');
  });
});

test.describe('Book Options code font', () => {
  test('sets the font for preformatted text and is out of reach for a PDF project', async ({
    page,
  }, testInfo) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importMarkdown(page);

    const openBookOptions = async () => {
      await page.getByTestId('ribbon-tab-typeset').click();
      await page.getByTestId('btn-more-typeset-options').click();
      await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
      await openOptionsSection(page, 'pre');
    };
    await openBookOptions();
    const select = page.getByTestId('select-code-font');
    await expect(select).toContainText(/Match body font/i);
    await expect(page.getByTestId('book-opt-reason-code-font')).toHaveText(/Not in preview/i);

    await select.click();
    await page.getByRole('option', { name: 'Liberation Serif' }).click();
    await expect(select).toContainText('Liberation Serif');
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close Book Options' }).click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();

    // The value comes back from the core on reopen, and the book compiles with it.
    await openBookOptions();
    await expect(page.getByTestId('select-code-font')).toContainText('Liberation Serif');
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close Book Options' }).click();
    await page.getByTestId('ribbon-compile-book').click();
    const telemetry = await page.evaluate(() => window.__quireAgent.waitForCompile(60_000));
    expect(telemetry.compileState).toBe('ready');
    // Liberation Serif is proportional rather than fixed-pitch, so preflight warns when it is set as the code font.
    await expect(page.getByTestId('status-warnings')).toHaveCount(1);
    await page.getByTestId('status-warnings').click();
    await expect(page.getByTestId('craft-inspector')).toContainText(/proportional/i);
    await page.getByTestId('craft-inspector-close').click();

    // A PDF project cannot typeset, so Book Options and its code font stay out of reach.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'scan.pdf',
      mimeType: 'application/pdf',
      buffer: buildSamplePdf({ pages: 8 }),
    });
    // Only Local Native needs confirmation to leave the edited book.
    if (testInfo.project.name === 'local-native') await page.getByTestId('confirm-replace-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-source-kind', 'pdf');
    await expect(page.getByTestId('ribbon-tab-typeset')).toBeDisabled();
    await expect(page.getByTestId('select-code-font')).toHaveCount(0);
  });
});

test.describe('Informational import notes are not warnings', () => {
  test('a pandoc-style EPUB shows no warning and downloads its Reading PDF without a check, while the Inspector lists its notes', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'pandoc-folio.epub', buildPandocNavEpub(), 'Pandoc Folio');
    await markPrinterChecked(page);
    await page.getByTestId('ribbon-compile-book').click();
    const telemetry = await page.evaluate(() => window.__quireAgent.waitForCompile(60_000));
    expect(telemetry.compileState).toBe('ready');
    await expect(page.getByTestId('status-layout-clean')).toBeVisible();
    await expect(page.getByTestId('status-warnings')).toHaveCount(0);

    // The section stays closed with nothing counted, and still lists the note when opened.
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('inspector-tab-warnings')).toContainText('0');
    await page.getByTestId('inspector-tab-warnings').click();
    const warnings = page.getByTestId('inspector-section-warnings');
    await expect(warnings).toContainText('navigation lists');
    await page.getByTestId('craft-inspector-close').click();

    const preflight = page.getByTestId('export-preflight-dialog');
    const [download] = await Promise.all([
      page.waitForEvent('download', { timeout: 60_000 }),
      (await chooseExport(page, 'reading_pdf')).click(),
    ]);
    expectValidPdfBuffer(await readDownloadBuffer(download));
    await expect(preflight).toHaveCount(0);
    // The phone bar has no room to say nothing is wrong, at any width.
    for (const width of [600, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(page.getByTestId('status-layout-clean'), `${width}`).toHaveCount(0);
    }
  });

  test('a book with a real warning still stops at the export preflight', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(
      page,
      'missing-mark.epub',
      buildSampleEpub({
        title: 'Missing Mark Codex',
        chapters: 2,
        paragraphsPerChapter: 4,
        openingParagraph: 'A private mark  that no bundled font can draw.',
      }),
      'Missing Mark Codex',
    );
    // The banner is dismissible. Its Quick Preview finding stays actionable before compile.
    const banner = page.getByTestId('missing-glyph-banner');
    await expect(banner).toContainText('U+E000');
    await page.getByTestId('missing-glyph-dismiss').click();
    await expect(banner).toBeHidden();
    await markPrinterChecked(page);
    const warningButton = page.getByTestId('status-warnings');
    await expect(warningButton).toHaveAttribute('data-q-tip', /^1 layout/i);
    await warningButton.click();
    const warnings = page.getByTestId('inspector-section-warnings');
    await expect(warnings).toContainText('Chapter preview');
    await expect(warnings.getByTestId('inspector-warning-page')).toHaveCount(0);
    await expect(warnings).toContainText('U+E000');
    await expect(warnings).toContainText(await page.getByTestId('select-font-family').innerText());
    await warnings.getByRole('button', { name: 'Add Font' }).click();
    await expect(page.getByTestId('assets-upload-font')).toBeVisible();
    await expect(page.getByTestId('assets-dialog')).toContainText('U+E000');
    await expect(page.getByTestId('assets-google-fonts-link')).toHaveAttribute(
      'href',
      'https://fonts.google.com/noto',
    );
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('assets-dialog')).toBeHidden();
    await expect(warnings).toContainText('U+E000');
    await page.getByTestId('craft-inspector-close').click();

    await (await chooseExport(page, 'reading_pdf')).click();
    const preflight = page.getByTestId('export-preflight-dialog');
    await expect(preflight).toBeVisible({ timeout: 60_000 });
    await expect(page.getByTestId('preflight-findings')).toContainText(/1\s*layout or binding warning/);
    await page.keyboard.press('Escape');
    await expect(preflight).toBeHidden();

    // The compiled book replaces the preview scope without duplicating its count.
    await expect(warningButton).toHaveAttribute('data-q-tip', /^1 layout/i);
    await warningButton.click();
    await expect(warnings).not.toContainText('Chapter preview');
    await expect(warnings).toContainText('U+E000');
    const jump = warnings.getByTestId('inspector-warning-page').first();
    await expect(jump).toBeVisible();
    const target = Number((await jump.innerText()).match(/\d+/)?.[0]);
    expect(target).toBeGreaterThan(1);
    await jump.click();
    await expect(page.getByTestId(`spread-page-${target}`)).toBeVisible();
  });
});

for (const locale of ['en-US', 'pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`Locale: ${locale} preformatted text and code font layout`, () => {
    test.use({ locale });

    test('the Text view listing and Book Options pass the layout audit in Light and Dark', async ({
      page,
    }) => {
      test.setTimeout(240_000);
      await openStudio(page, { width: 1366, height: 768 });
      await importMarkdown(page);
      for (const theme of ['light', 'dark'] as const) {
        // The theme toggle hides at phone width, so pick the theme at desktop width first.
        await page.setViewportSize({ width: 1366, height: 768 });
        await setTheme(page, theme);
        for (const size of [
          { width: 1366, height: 768 },
          { width: 390, height: 844 },
        ]) {
          await page.setViewportSize(size);
          const at = `${locale} ${size.width}x${size.height} ${theme}`;
          // Opening Book Options from the Typeset tab leaves Text view, so come back each pass.
          const card = await openTextView(page);
          await card.scrollIntoViewIfNeeded();
          await auditClean(page, `Text view ${at}`);

          await page.getByTestId('ribbon-tab-typeset').click();
          await page.getByTestId('btn-more-typeset-options').click();
          const dialog = page.getByTestId('typeset-craft-dialog');
          await expect(dialog).toBeVisible();
          await openOptionsSection(page, 'pre');
          await page.getByTestId('select-code-font').scrollIntoViewIfNeeded();
          await auditClean(page, `Book Options ${at}`);
          await page.keyboard.press('Escape');
          await expect(dialog).toBeHidden();
        }
      }
    });
  });
}
