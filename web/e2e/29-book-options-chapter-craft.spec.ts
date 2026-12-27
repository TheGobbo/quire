import { expect, type Page, test } from './test';
import { whilePending } from './pendingOperation';
import { buildSampleEpub } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, openOptionsSection, openPagePaper, openStudio, openTab } from './helpers';

const CRAFT_EPUB = buildSampleEpub({ title: 'Chapter Craft', chapters: 3, paragraphsPerChapter: 6 });

interface AuditReport {
  clippedControls: unknown[];
  horizontalOverflows: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  runtimeErrors: string[];
}

async function openBookPages(page: Page, viewport?: { width: number; height: number }) {
  await openStudio(page, viewport);
  await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
  await openTab(page, 'design');
  await page.getByTestId('ribbon-book-pages').click();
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

/** Book Options at Running Heads, with the page number select. */
async function openHeads(page: Page) {
  await openStudio(page, { width: 1366, height: 800 });
  await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
  await openTab(page, 'design');
  await page.getByTestId('btn-more-typeset-options').click();
  await openOptionsSection(page, 'heads');
}

const headsLink = (page: Page) => page.locator('[data-testid="book-options-preview"] [data-active-link]');

async function expectAuditClean(page: Page) {
  await dismissVisibleNotices(page);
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
  test('a refused text draft stays visible and focused until corrected, including across section changes', async ({
    page,
  }) => {
    await openStudio(page);
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    for (const [section, field, next, valid, reason] of [
      ['openings', 'input-scene-break-glyph', 'pages', '* * *', 'scene-break-glyph-error'],
      ['pages', 'input-toc-title', 'heads', 'Chapters', 'toc-title-error'],
    ] as const) {
      await openOptionsSection(page, section);
      if (section === 'pages') await page.getByTestId('switch-toc-enabled').click();
      const input = page.getByTestId(field);
      const draft = valid.repeat(100);
      await input.fill(draft);
      await page.getByTestId(`options-section-${next}`).click();
      await expect(input).toHaveAttribute('aria-invalid', 'true');
      await expect(input).toBeFocused();
      await expect(input).toBeInViewport({ ratio: 1 });
      const message = await page.getByTestId(reason).innerText();
      expect(message).toContain(await input.getAttribute('aria-label'));
      expect(message).toContain(String(draft.length));
      await expect(input).toHaveAccessibleDescription(message);
      await expect(page.getByTestId(reason)).toBeInViewport({ ratio: 1 });
      // A section switch unmounts the field before the verdict, so keep the notification.
      await expect(page.getByTestId('toast-danger')).toContainText((await input.getAttribute('aria-label'))!);
      await dismissVisibleNotices(page);
      await page.getByTestId('book-options-close').click();
      await expect(input).toBeFocused();
      await expect(input).toHaveValue(draft);
      await expect(page.getByTestId('toast-danger')).toHaveCount(0);
      await input.fill(valid);
      await openOptionsSection(page, next);
      await openOptionsSection(page, section);
      await expect(input).toHaveValue(valid);
      await expect(input).not.toHaveAttribute('aria-invalid', 'true');
    }
    await page.getByTestId('book-options-close').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();
  });

  test('after a choice, moving over the field links its preview part again and leaving unlinks it', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 800 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'heads');
    const linked = page.locator('[data-testid="book-options-preview"] [data-active-link]');
    const select = page.getByTestId('select-page-number-position');
    const away = (await page.getByTestId('typeset-craft-dialog').getByRole('heading').first().boundingBox())!;
    for (const choice of ['Top outer', 'Bottom center']) {
      await select.hover();
      await expect(linked).toHaveAttribute('data-active-link', 'pageNumbers');
      await select.click();
      await page.getByRole('option', { name: choice, exact: true }).click();
      await expect(select).toBeFocused();
      await page.mouse.move(away.x + 4, away.y + 4, { steps: 3 });
      await expect(linked).toHaveCount(0);
      await select.hover();
      await expect(linked).toHaveAttribute('data-active-link', 'pageNumbers');
      await page.mouse.move(away.x + 4, away.y + 4, { steps: 3 });
      await expect(linked).toHaveCount(0);
    }
  });

  test('a preview mark follows the mouse alone and ends when the pointer leaves, whatever it pressed', async ({ page }) => {
    await openHeads(page);
    const select = page.getByTestId('select-page-number-position');
    const chosen = (await select.innerText()).trim();
    const away = (await page.getByTestId('typeset-craft-dialog').getByRole('heading').first().boundingBox())!;
    const presses: [string, () => Promise<void>][] = [
      ['open a list and press Escape', async () => {
        await select.click();
        await expect(page.getByRole('listbox')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByRole('listbox')).toBeHidden();
      }],
      ['pick the option already chosen', async () => {
        await select.click();
        await page.getByRole('option', { name: chosen, exact: true }).click();
        await expect(page.getByRole('listbox')).toBeHidden();
      }],
      ['click a number field and change nothing', () => page.getByTestId('input-running-head-size').click()],
      ['press the segment already chosen', () => page.getByTestId('case-running-head-as_written').click()],
    ];
    for (const [does, press] of presses) {
      await press();
      await page.mouse.move(away.x + 4, away.y + 4, { steps: 3 });
      await expect(headsLink(page), does).toHaveCount(0);
    }
  });

  test('keyboard focus lights a preview mark, and a choice by key clears it', async ({ page }) => {
    await openHeads(page);
    const select = page.getByTestId('select-page-number-position');
    const chosen = (await select.innerText()).trim();
    await page.getByTestId('toggle-running-head-italic').focus();
    await page.keyboard.press('Tab');
    await expect(select).toBeFocused();
    await expect(headsLink(page)).toHaveAttribute('data-active-link', 'pageNumbers');
    await page.keyboard.press('ArrowDown');
    await expect(page.getByRole('listbox')).toBeVisible();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await expect(select).not.toHaveText(chosen);
    await expect(select).toBeFocused();
    await expect(headsLink(page)).toHaveCount(0);
  });

  test.describe('on a touch screen', () => {
    test.use({ hasTouch: true });

    test('a choice in a list clears the preview mark the tap lit', async ({ page }) => {
      await openHeads(page);
      const linked = headsLink(page);
      const select = page.getByTestId('select-page-number-position');
      const chosen = (await select.innerText()).trim();
      await select.tap();
      await expect(linked).toHaveAttribute('data-active-link', 'pageNumbers');
      await page.getByRole('option').filter({ hasNotText: chosen }).first().tap();
      await expect(select).not.toHaveText(chosen);
      await expect(linked).toHaveCount(0);
    });
  });

  test('a corrected heading leaves Customize reachable on a phone', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'contents.epub', CRAFT_EPUB, 'Chapter Craft');
    await id('ribbon-tab-design').click();
    await id('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await id('switch-toc-enabled').click();
    const input = id('input-toc-title');
    await input.fill('Contents'.repeat(100));
    await id('book-options-close').click();
    await expect(input).toHaveAttribute('aria-invalid', 'true');
    await expect(input).toBeFocused();
    await expect(id('toc-title-error')).toBeInViewport({ ratio: 1 });
    await expect(id('toast-danger')).toHaveCount(0);
    const customize = id('book-options-customize-pages');
    await customize.click({ trial: true });
    await input.fill('Contents');
    await input.press('Enter');
    await expect(id('toc-title-error')).toBeHidden();
    await customize.click();
    await expect(id('page-design-dialog')).toBeVisible();
  });

  test('Book Pages returns each rejection to the field that caused it and keeps sibling drafts', async ({ page }) => {
    await openBookPages(page);
    const id = (name: string) => page.getByTestId(name);
    const reason = id('page-design-text-reason');
    const controls = ['title', 'subtitle', 'author'].map((key) => id(`page-design-${key}-input`));
    const draft = 'A'.repeat(512);
    for (const input of controls) await input.fill(draft);
    for (const input of controls) {
      await id('book-pages-close').click();
      await expect(input).toBeFocused();
      await expect(input).toHaveAttribute('aria-invalid', 'true');
      await expect(input).toHaveValue(draft);
      await expect(reason).toContainText((await input.getAttribute('aria-label'))!);
      await expect(reason).toContainText(String(draft.length));
      await expect(reason).toBeInViewport({ ratio: 1 });
      await expect(input).toHaveAccessibleDescription(await reason.innerText());
      await expect(id('toast-danger')).toHaveCount(0);
      await input.fill('Alder');
    }
    await id('book-pages-close').click();
    await expect(id('page-design-dialog')).toBeHidden();
    await id('ribbon-book-pages').click();
    for (const input of controls) await expect(input).toHaveValue('Alder');
    await id('book-pages-close').click();
    await id('btn-settings').click();
    await openOptionsSection(page, 'help', 'settings-dialog');
    await expect(id('settings-problem-log')).toContainText(String(draft.length));
  });

  test('Tab keeps the next control and the reason for the previous draft visible on short phones', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openBookPages(page, { width: 390, height: 667 });
    const note = id('page-design-text-reason').and(page.getByRole('alert'));
    for (const [width, height, name, key, next] of [
      [390, 667, 'subtitle', 'Tab', 'page-design-author-input'],
      [390, 701, 'author', 'Shift+Tab', 'page-design-subtitle-input'],
      [320, 568, 'author', 'Tab', 'book-pages-footer-metrics'],
    ] as const) {
      await page.setViewportSize({ width, height });
      const input = id(`page-design-${name}-input`);
      await input.fill('A'.repeat(550));
      await input.press(key);
      await expect(input).toHaveAttribute('aria-invalid', 'true');
      await expect(id(next)).toBeFocused();
      await expect(id(next)).toBeInViewport({ ratio: 1 });
      await expect(note).toBeInViewport({ ratio: 1 });
      await expect(id('toast-danger')).toHaveCount(0);
      // A scroll cue can paint over text even when the text is in the viewport.
      expect(await note.evaluate((el) => {
        const cue = el.closest('[data-q-slot="dialog"]')?.querySelector('[data-testid="dialog-scroll-cue"]');
        return !cue || el.getBoundingClientRect().bottom <= cue.getBoundingClientRect().top;
      })).toBe(true);
      await input.fill('Alder');
      await expect(note).toBeHidden();
    }
    await id('book-pages-close').click();
    await expect(id('page-design-dialog')).toBeHidden();
  });

  test('a delayed refusal respects manual scrolling and leaves the title correctable', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openBookPages(page, { width: 320, height: 504 });
    const title = id('page-design-title-input');
    await title.fill('A'.repeat(321));
    await whilePending(page, 'bookTitle', () => title.press('Enter'), async () => {
      await title.hover();
      await page.mouse.wheel(0, -700);
      await expect(title).not.toBeInViewport();
    });
    await expect(title).toHaveAttribute('aria-invalid', 'true');
    await id('toast-action-danger').click({ trial: true });
    await expect(title).not.toBeInViewport();
    await dismissVisibleNotices(page);
    await title.click();
    await title.fill('Alder');
    await id('book-pages-close').click();
    await expect(id('page-design-dialog')).toBeHidden();
    await id('ribbon-tab-design').click();
    await id('ribbon-book-pages').click();
    await expect(title).toHaveValue('Alder');
    await expect(title).not.toHaveAttribute('aria-invalid', 'true');
  });

  test('Book Pages marks partial title previews until the text fits on one page', async ({ page }) => {
    await openBookPages(page);
    const title = page.getByTestId('page-design-title-input');
    const stage = page.getByTestId('book-pages-stage');
    const range = stage.getByText(/Page 1 of [2-9]/);
    await title.fill('WWWWWWWWWW '.repeat(27).trim());
    await title.press('Enter');
    await expect(range).toBeInViewport();
    await page.setViewportSize({ width: 390, height: 844 });
    await stage.getByText('Spread', { exact: true }).click();
    await expect(page.getByTestId('book-pages-spread-view')).toBeVisible();
    await expect(range).toBeInViewport();
    await title.fill('Chapter Craft');
    await title.press('Enter');
    await expect(range).toHaveCount(0);
    await expectAuditClean(page);
  });

  test('Book Pages text fields fill their rows across desktop and phone layouts', async ({ page }) => {
    await openBookPages(page);
    const dialog = page.getByTestId('page-design-dialog');
    const fields = dialog.getByRole('textbox');
    for (const kind of ['title', 'epigraph']) {
      if (kind === 'epigraph') {
        await page.getByTestId('book-pages-add-btn').click();
        await page.getByTestId('book-pages-add-kind-epigraph').click();
        await page.getByTestId('book-pages-add-confirm').click();
        await expect(page.getByTestId('page-design-added-text')).toBeVisible();
      }
      await expect(fields).toHaveCount(3);
      for (const viewport of [{ width: 1366, height: 768 }, { width: 390, height: 844 }]) {
        await page.setViewportSize(viewport);
        await expect.poll(() => fields.evaluateAll((inputs) =>
          inputs.filter((input) => {
            const row = input.closest('[data-field]')!;
            return Math.abs(row.getBoundingClientRect().width - input.getBoundingClientRect().width) > 1;
          }).map((input) => input.getAttribute('data-testid')),
        )).toEqual([]);
      }
    }
  });

  test('the book language is named, corrected, shown in the preview, and returned to Auto', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    const epub = buildSampleEpub({ title: 'Chapter Craft', chapters: 3, lang: 'vi' });
    await importEpubFromWelcome(page, 'chapter-craft.epub', epub, 'Chapter Craft');
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    await pickNth(page, 'select-chapter-label-mode', 3);
    const label = page.getByTestId('book-preview-chapter-label');
    await expect(label).toBeVisible();
    const sourceLabel = await label.textContent();

    await openOptionsSection(page, 'pages');
    await page.getByTestId('switch-toc-enabled').click();
    const heading = page.getByTestId('book-preview-toc-heading');
    await expect(heading).toBeVisible();
    const sourceHeading = await heading.textContent();
    const language = page.getByTestId('select-book-language');
    const unbroken = page.getByTestId('book-opt-reason-language-hyphens');
    await expect(language).toHaveText('Auto (Vietnamese)');
    await expect(unbroken).toBeVisible();

    await language.click();
    await page.getByRole('option', { name: 'Portuguese', exact: true }).click();
    await expect(language).toHaveText('Portuguese');
    await expect(unbroken).toHaveCount(0);
    await expect(heading).toHaveText('Sumário');
    await page.getByTestId('book-preview-chapter').click();
    await expect(label).toHaveText('CAPÍTULO 12');
    await page.getByTestId('book-options-close').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 40_000,
    });

    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await expect(language).toHaveText('Portuguese');
    await pickNth(page, 'select-book-language', 0);
    await expect(language).toHaveText('Auto (Vietnamese)');
    await expect(unbroken).toBeVisible();
    await page.getByTestId('book-preview-toc').click();
    await expect(heading).toHaveText(sourceHeading!);
    await page.getByTestId('book-preview-chapter').click();
    await expect(label).toHaveText(sourceLabel!);
  });

  test('search opens each page margin beside its band in Page & Paper, and an edit reaches the preview', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    const dialog = page.getByTestId('page-paper-dialog');
    const preview = page.getByTestId('page-paper-preview');
    for (const [side, link, axis, value] of [
      ['inner', 'marginInner', 'width', '30'],
      ['outer', 'marginOuter', 'width', '24.5'],
      ['top', 'marginTop', 'height', '28'],
      ['bottom', 'marginBottom', 'height', '32.5'],
    ] as const) {
      await page.keyboard.press('ControlOrMeta+k');
      const search = page.getByTestId('command-palette-input');
      await search.fill(`${side} margin`);
      await search.press('Enter');
      const input = page.getByTestId(`input-margin-${side}-dialog`);
      await expect(input).toBeFocused();
      await expect(input).toBeInViewport({ ratio: 1 });
      await expect(preview).toHaveAttribute('data-view', 'pages');
      const bands = preview.locator(`[data-link="${link}"]`);
      await expect(bands).toHaveCount(2);
      await expect(preview.locator(`[data-link="${link}"][data-linked]`)).toHaveCount(2);
      await expect(preview.locator('[data-link^="margin"][data-linked]')).toHaveCount(2);
      const dimension = preview.locator(`[data-dim="${link}"]`);
      const original = await input.inputValue();
      await expect(dimension).toHaveText(`${original} mm`);
      await expect(dimension).toBeVisible();

      const before = (await bands.first().boundingBox())![axis];
      await input.fill(value);
      await input.press('Enter');
      await expect(dimension).toHaveText(`${value} mm`);
      await expect.poll(async () => (await bands.first().boundingBox())![axis]).toBeGreaterThan(before);
      await input.fill(original);
      await input.press('Enter');
      await expect(dimension).toHaveText(`${original} mm`);

      // A click on the band leads back to its field.
      await bands.first().click({ position: { x: 3, y: 3 } });
      await expect(input).toBeFocused();
      await expectAuditClean(page);
      await page.getByTestId('page-paper-close').click();
      await expect(dialog).toBeHidden();
    }
  });

  test('a drawn part pressed again keeps its field focused with its own ring, and taking up the field ends the jump mark', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    const dialog = await openPagePaper(page);
    const select = page.getByTestId('select-trim-preset-dialog');
    const row = dialog.locator('[data-field="trim_preset"]');
    const cell = page.getByTestId('page-paper-preview').locator('[data-part="cells"]');
    // A choice by mouse leaves the select focused, with no ring.
    await pickNth(page, 'select-trim-preset-dialog', 0);
    await expect(select).toBeFocused();
    for (let press = 0; press < 3; press += 1) {
      await cell.click();
      await expect(select).toBeFocused();
      await expect(cell).toHaveAttribute('data-linked', '');
      await expect(row).toHaveAttribute('data-linked', '');
      await expect.poll(() => select.evaluate((el) => el.matches(':focus-visible'))).toBe(true);
      await expect(row).toHaveCSS('outline-style', 'none');
    }
    // Opening the list takes up the field: the jump mark ends, and the part stays linked.
    await select.click();
    await expect(page.getByRole('listbox')).toBeVisible();
    await expect(row).not.toHaveAttribute('data-linked', '');
    await expect(row).toHaveCSS('outline-style', 'none');
    await expect(cell).toHaveAttribute('data-linked', '');
    await page.keyboard.press('Escape');
    await expect(select).toBeFocused();
    await expect(cell).toHaveAttribute('data-linked', '');
  });

  for (const viewport of [{ width: 1366, height: 768 }, { width: 390, height: 844 }]) {
    test(`a narrow margin warning opens its Page Margins field beside the preview at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
      await openPagePaper(page, 'margins');
      for (const side of ['inner', 'top']) {
        const input = page.getByTestId(`input-margin-${side}-dialog`);
        await input.fill('2');
        await input.press('Enter');
        await expect(input).toHaveValue('2');
      }
      await page.getByTestId('page-paper-close').click();
      await page.getByTestId('ribbon-compile-book').click();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
        'data-quire-compile-state', 'ready', { timeout: 40_000 },
      );
      await page.setViewportSize(viewport);
      for (const [side, name] of [['inner', 'Inner margin'], ['top', 'Top margin']] as const) {
        await page.getByTestId('status-inspector-toggle').click();
        const head = page.getByTestId('inspector-tab-warnings');
        if ((await head.getAttribute('aria-expanded')) !== 'true') await head.click();
        const section = page.getByTestId('inspector-section-warnings');
        await section.getByRole('button', { name, exact: true }).first().click();
        const input = page.getByTestId(`input-margin-${side}-dialog`);
        await expect(input).toBeFocused();
        await expect(input).toBeInViewport({ ratio: 1 });
        const preview = page.getByTestId('page-paper-preview');
        await expect(preview).toHaveAttribute('data-view', 'pages');
        await expect(preview.locator('[data-link^="margin"][data-linked]')).toHaveCount(2);
        await page.getByTestId('page-paper-close').click();
        await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
        const close = page.getByTestId('craft-inspector-close');
        if (await close.isVisible()) await close.click();
      }
    });
  }

  test('Reset leaves the margins to Page & Paper and resets everything else in one undo step', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    const commit = async (testId: string, value: string) => {
      const input = page.getByTestId(testId);
      await input.fill(value);
      await input.press('Enter');
      await expect(input).toHaveValue(value);
    };
    await openPagePaper(page, 'margins');
    await commit('input-margin-inner-dialog', '7');
    await commit('input-margin-outer-dialog', '6');
    await page.getByTestId('page-paper-close').click();

    await page.getByTestId('btn-more-typeset-options').click();
    const topSpace = page.getByTestId('input-chapter-top-space');
    const before = await topSpace.inputValue();
    await commit('input-chapter-top-space', '3');
    const reset = page.getByTestId('book-options-reset');
    await reset.click();
    await expect(topSpace).toHaveValue(before);
    // The margins belong to Page & Paper, so they do not keep Book Options from its defaults.
    await expect(reset).toBeDisabled();
    await expectAuditClean(page);
    await page.getByTestId('book-options-close').click();
    await openPagePaper(page, 'margins');
    await expect(page.getByTestId('input-margin-inner-dialog')).toHaveValue('7');
    await expect(page.getByTestId('input-margin-outer-dialog')).toHaveValue('6');
    await page.getByTestId('page-paper-close').click();
    await page.keyboard.press('ControlOrMeta+z');
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'opener');
    await expect(topSpace).toHaveValue('3');
  });

  test('label line, title type, accent ink, running heads, and lead-in drive the schematic preview and reset cleanly', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'chapter-craft.epub', CRAFT_EPUB, 'Chapter Craft');
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    const dialog = page.getByTestId('typeset-craft-dialog');
    await expect(dialog).toBeVisible();

    // The opener's reset starts disabled while each of its settings is at its core default.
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
    // A supplementary character counts once in the core. HTML maxlength would cut this paste.
    const mixed = '𝔸'.repeat(20) + ' II';
    await labelText.click();
    await labelText.press('ControlOrMeta+a');
    await page.keyboard.insertText(mixed);
    await labelText.press('Enter');
    await expect(labelText).toHaveValue(mixed);
    await labelText.fill(mixed.repeat(4));
    await labelText.press('Enter');
    await expect(labelText).toHaveAttribute('aria-invalid', 'true');
    await expect(labelText).toHaveValue(mixed.repeat(4));
    await expect(page.getByTestId('chapter-label-text-error')).toContainText('Label text');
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
    const inkHex = page.locator('[data-testid="accent-ink-name"] + span');
    await expect(inkHex).toHaveText('#8B2626');
    // The custom disc opens the system colour picker; its colour commits through core's check.
    await page.getByTestId('accent-custom-picker').fill('#336699');
    await expect(titleEl).toHaveAttribute('data-ink', '#336699');
    await expect(page.getByTestId('accent-ink-name')).toHaveText('Custom');
    await expect(inkHex).toHaveText('#336699');
    await expect(page.getByTestId('accent-swatch-venetianRed')).toHaveAttribute('aria-checked', 'false');
    await expect(page.getByTestId('input-accent-custom')).toHaveCount(0);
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

    // A preview jump frames the field once. Keyboard navigation keeps the same focus cue.
    await page.getByTestId('book-preview-body').click();
    const sceneBreak = page.getByTestId('book-options-preview').locator('[data-link="sceneBreak"]');
    const glyph = page.getByTestId('input-scene-break-glyph');
    await sceneBreak.click();
    await expect(glyph).toBeFocused();
    await expect(glyph).toHaveCSS('box-shadow', /inset/);
    await expect(dialog.locator('[data-field][data-linked]')).toHaveCSS('outline-style', 'none');
    await expect(sceneBreak).toHaveAttribute('data-linked', '');
    const initialBreak = await glyph.inputValue();
    await glyph.fill('*');
    await expect(glyph).toBeFocused();
    await expect(sceneBreak).not.toHaveAttribute('data-linked', '');
    await glyph.fill(initialBreak);
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('book-options-open-assets')).toBeFocused();
    await expect(dialog.locator('[data-field][data-linked]')).toHaveCount(0);
    await expect(sceneBreak.and(page.locator('[data-linked]'))).toHaveCount(0);
    await page.keyboard.press('Shift+Tab');
    await expect(glyph).toBeFocused();
    await expect(glyph).toHaveCSS('box-shadow', /inset/);

    await expectAuditClean(page);

    // Each section's reset puts back only its own settings, disables itself, and hands focus to Close.
    const resetBtn = page.getByTestId('book-options-reset');
    await expect(resetBtn).toHaveText('Reset Drop Caps, Lead-In & Breaks');
    await expect(resetBtn).toBeEnabled();
    await resetBtn.click();
    await expect(resetBtn).toBeDisabled();
    await expect(page.getByTestId('book-options-close')).toBeFocused();
    await expect(page.getByTestId('input-lead-in-words')).toBeDisabled();
    await expect(leadIn).toHaveCount(0);

    // The opener kept its label line and title type until its own reset.
    await openOptionsSection(page, 'opener');
    await expect(resetBtn).toHaveText('Reset Chapter Opener');
    await expect(page.getByTestId('select-chapter-label-mode')).not.toContainText('Off');
    await expect(resetBtn).toBeEnabled();
    await resetBtn.click();
    await expect(resetBtn).toBeDisabled();
    await expect(page.getByTestId('select-chapter-label-mode')).toContainText('Off');
    await expect(labelEl).toHaveCount(0);
    await expect(page.getByTestId('input-chapter-title-size')).toHaveValue('15');

    // The ink is still custom: the opener reset left the Accent Ink section alone.
    await openOptionsSection(page, 'accent');
    await expect(page.getByTestId('accent-swatch-none')).toHaveAttribute('aria-checked', 'false');
    await resetBtn.click();
    await expect(page.getByTestId('accent-swatch-none')).toHaveAttribute('aria-checked', 'true');
    await expect(resetBtn).toBeDisabled();

    // The running heads were changed too, and still are.
    await openOptionsSection(page, 'heads');
    await expect(resetBtn).toBeEnabled();
  });

  test('page numbering controls drive the body preview, dim when hidden, and reset cleanly', async ({ page }) => {
    await openHeads(page);
    const id = (name: string) => page.getByTestId(name);
    const folioParts = page.locator('[data-testid="book-options-preview"] [data-part="pageNumbers"]');
    const versoFolio = id('book-preview-folio-verso');
    const rectoFolio = id('book-preview-folio-recto');
    const heads = id('book-preview-running-header-right');

    // Defaults: folios visible at bottom center; Start numbering at First page (24 / 25); First number 1; Size 8.5 pt.
    await expect(folioParts).toHaveCount(2);
    await expect(versoFolio).toHaveText('24');
    await expect(rectoFolio).toHaveText('25');
    await expect(id('input-page-number-first')).toHaveValue('1');
    await expect(id('input-page-number-size')).toHaveValue('8.5');
    await expect(id('select-page-number-chapter')).toHaveCount(0);

    // Custom first number and size update the live folio preview.
    await setNumber(page, 'input-page-number-first', '240');
    await expect(versoFolio).toHaveText('263');
    await expect(rectoFolio).toHaveText('264');
    await setNumber(page, 'input-page-number-size', '11');
    await expect(id('input-page-number-size')).toHaveValue('11');

    // Start numbering at Specific chapter removes the 4-page blind front-matter offset in the preview
    // and reveals the chapter picker.
    await id('select-page-number-start').click();
    await page.getByRole('option', { name: 'Specific chapter', exact: true }).click();
    await expect(versoFolio).toHaveText('259');
    await expect(rectoFolio).toHaveText('260');
    await expect(id('select-page-number-chapter')).toBeVisible();
    await expect(id('select-page-number-chapter')).toBeEnabled();
    await id('select-page-number-chapter').click();
    await page.getByRole('option').nth(1).click();

    // Hiding page numbers omits folios, keeps running heads, and dims the numbering sub-group with a reason.
    await id('select-page-number-position').click();
    await page.getByRole('option', { name: 'None', exact: true }).click();
    await expect(folioParts).toHaveCount(0);
    await expect(versoFolio).toHaveCount(0);
    await expect(rectoFolio).toHaveCount(0);
    await expect(heads).toBeVisible();
    await expect(id('book-opt-reason-page-numbers')).toBeVisible();
    await expect(id('select-page-number-start')).toBeDisabled();
    await expect(id('input-page-number-first')).toBeDisabled();
    await expect(id('input-page-number-size')).toBeDisabled();
    await expectAuditClean(page);

    // Reset restores page numbering defaults in this section.
    const resetBtn = id('book-options-reset');
    await expect(resetBtn).toBeEnabled();
    await resetBtn.click();
    await expect(resetBtn).toBeDisabled();
    await expect(folioParts).toHaveCount(2);
    await expect(versoFolio).toHaveText('24');
    await expect(rectoFolio).toHaveText('25');
    await expect(id('select-page-number-position')).toContainText('Bottom center');
    await expect(id('input-page-number-first')).toHaveValue('1');
    await expect(id('input-page-number-size')).toHaveValue('8.5');
    await expect(id('book-opt-reason-page-numbers')).toHaveCount(0);
    await expectAuditClean(page);
  });
});
