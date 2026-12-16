import { expect, type Locator, test } from './test';
import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { buildSampleEpub } from './fixtures';
import {
  importEpubFromWelcome,
  openAssetsFromPalette,
  openOptionsSection,
  openStudio,
  segmentedChoiceFaults,
} from './helpers';

/** Both corners of the header follow the inner curve of the surrounding frame. */
async function expectHeaderCurve(shell: Locator) {
  const corners = await shell.evaluate((el) => {
    const frame = getComputedStyle(el);
    const header = getComputedStyle(el.querySelector('[data-q-dialog-dismiss]')!.parentElement!);
    return (['Left', 'Right'] as const).map((side) => {
      const corner = `borderTop${side}Radius` as const;
      const outer = parseFloat(frame[corner]);
      const [x, y = x] = header[corner].split(' ').map(parseFloat);
      const horizontal = parseFloat(frame[`border${side}Width`]);
      const vertical = parseFloat(frame.borderTopWidth);
      return { actual: [x, y], expected: [outer - horizontal, outer - vertical] };
    });
  });
  for (const { actual, expected } of corners) expect(actual).toEqual(expected);
}

test('asset headings span the library and every upload action matches its fields', async ({ page }) => {
  await openStudio(page, { width: 1366, height: 768 });
  await openAssetsFromPalette(page);
  const dialog = page.getByTestId('assets-dialog');
  await expect(dialog).toBeVisible();
  for (const width of [1366, 390]) {
    await page.setViewportSize({ width, height: 768 });
    const headings = dialog.locator('[data-q-slot="section-heading"][data-ruled]');
    await expect(headings).toHaveCount(3);
    const spans = await headings.evaluateAll((nodes) =>
      nodes.map((el) => Math.abs(el.closest('section')!.clientWidth - el.clientWidth)),
    );
    expect(Math.max(...spans), 'all rules run to the section edge').toBeLessThanOrEqual(1);

    const fieldHeight = (await dialog.getByTestId('assets-craft-id').boundingBox())!.height;
    const actions = dialog.locator(
      '[data-testid^="assets-upload-"], [data-testid="assets-bulk-upload-initials"], [data-testid="assets-google-fonts-link"]',
    );
    await expect(actions).toHaveCount(5);
    const heights = await actions.evaluateAll((nodes) => nodes.map((el) => el.getBoundingClientRect().height));
    for (const height of heights) expect(height).toBeCloseTo(fieldHeight, 0);
  }
});

test('selecting a section keeps its neighbours in place and its heading level with the rail', async ({ page }) => {
  await openStudio(page, { width: 1366, height: 768 });
  await page.getByTestId('btn-settings').click();
  const dialog = page.getByTestId('settings-dialog');
  const rail = dialog.locator('[data-q-slot="options-section-rail"]');
  const tabs = rail.getByRole('tab');
  await expect(tabs.first()).toBeVisible();
  await expectHeaderCurve(dialog);
  const top = (await tabs.first().boundingBox())!;
  const title = (await dialog.locator('[data-q-slot="section-heading"]').boundingBox())!;
  expect(title.y + title.height / 2).toBeCloseTo(top.y + top.height / 2, 0);

  await page.setViewportSize({ width: 1024, height: 768 });
  await expect(rail).toHaveAttribute('aria-orientation', 'horizontal');
  await page.evaluate(() => document.fonts.ready);
  const positions = () =>
    tabs.evaluateAll((nodes) =>
      nodes.map((node) => {
        const { x, width } = node.getBoundingClientRect();
        return { x, width };
      }),
    );
  const before = await positions();
  for (const tab of await tabs.all()) {
    await tab.click();
    await expect(tab).toHaveAttribute('aria-selected', 'true');
    expect(await positions()).toEqual(before);
  }
});

test.describe('narrow touch dialogs', () => {
  test.use({ hasTouch: true });

  test('swatches share rows and translated actions stay within the settings column', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 320, height: 844 });
    await page.getByTestId('btn-settings').click();
    const dialog = page.getByTestId('settings-dialog');
    const scroll = dialog.locator('[data-q-slot="options-scroll"]');
    const swatches = dialog.getByTestId('settings-accent-group');
    await expect(swatches).toBeVisible();
    const rows = await swatches.locator('[role="radio"], label[data-custom]').evaluateAll((nodes) =>
      new Set(nodes.map((el) => Math.round(el.getBoundingClientRect().top))).size,
    );
    expect(rows).toBeLessThanOrEqual(2);
    await expect(dialog.getByTestId('settings-locale-select')).toBeInViewport({ ratio: 1 });
    await openOptionsSection(page, 'help', 'settings-dialog');
    expect(await scroll.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    const buttons = scroll.locator('[data-q-slot="button"]').filter({ visible: true });
    for (const button of await buttons.all()) {
      await button.scrollIntoViewIfNeeded();
      await expect(button).toBeInViewport({ ratio: 1 });
    }
  });

  test('Local Native keeps every client choice whole as language, width and text size change', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Local MCP is native only');
    await openStudio(page, { width: 401, height: 844 });
    const rootSize = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));
    await page.getByTestId('btn-settings').click();
    const dialog = page.getByTestId('settings-dialog');
    const section = dialog.locator('[data-q-slot="options-scroll"]');
    const picker = dialog.getByTestId('settings-mcp-provider');
    const choices = picker.getByRole('radio');
    for (const { code, label } of SUPPORTED_LOCALES) {
      await openOptionsSection(page, 'appearance', 'settings-dialog');
      await dialog.getByTestId('settings-locale-select').click();
      await page.getByRole('option', { name: label, exact: true }).click();
      await expect(page.locator('html')).toHaveAttribute('lang', code);
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      await expect(choices).toHaveCount(4);
      for (const width of [320, 360, 390, 401]) {
        for (const scale of [1, 1.25, 1.5]) {
          await page.setViewportSize({ width, height: 844 });
          await page.evaluate(async (px) => {
            document.documentElement.style.fontSize = `${px}px`;
            await document.fonts.ready;
          }, rootSize * scale);
          const where = `${code} at ${width}px, ${scale * 100}% text`;
          expect(await section.evaluate((el) => el.scrollWidth - el.clientWidth), where).toBeLessThanOrEqual(1);
          expect(await segmentedChoiceFaults(choices), where).toEqual([]);
        }
      }
      await page.evaluate(() => { document.documentElement.style.fontSize = ''; });
      for (const choice of await choices.all()) {
        await choice.click();
        const snippet = page.getByTestId('settings-mcp-url-block');
        expect(await snippet.evaluate((el) => el.scrollWidth - el.clientWidth), code).toBeLessThanOrEqual(1);
      }
      await choices.first().click();
    }
  });

  test('translated signature controls and range examples fit the property sheet', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'es'));
    await openStudio(page, { width: 320, height: 844 });
    const book = buildSampleEpub({ title: 'Prueba', chapters: 2, paragraphsPerChapter: 3 });
    await importEpubFromWelcome(page, 'prueba.epub', book, 'Prueba');
    await page.getByTestId('ribbon-tab-impose').click();
    await expectHeaderCurve(page.getByTestId('phone-ribbon-sheet'));
    await page.getByTestId('ribbon-impose-options').click();
    const sheet = page.getByTestId('impose-options-dialog').locator('[data-q-slot="options-sheet"]');
    await expect(sheet).toBeVisible();
    await expectHeaderCurve(page.getByTestId('impose-options-dialog'));
    for (const id of ['input-custom-signatures', 'input-page-range', 'impose-options-open-signatures-map']) {
      const control = (await sheet.getByTestId(id).boundingBox())!;
      const area = (await sheet.boundingBox())!;
      expect(control.x + control.width, id).toBeLessThanOrEqual(area.x + area.width + 0.5);
      if (id.startsWith('input-')) expect(control.width, id).toBeCloseTo(area.width, 0);
    }
  });
});
