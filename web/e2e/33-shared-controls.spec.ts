import { expect, test, type Page } from './test';
import { buildSampleEpub } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, openStudio } from './helpers';

const title = 'The Bindery Chronicles';
const book = buildSampleEpub({ title, chapters: 4, paragraphsPerChapter: 4 });

async function openBook(page: Page, width: number) {
  await openStudio(page, { width, height: 844 });
  await importEpubFromWelcome(page, 'chapters.epub', book, title);
  await page.evaluate(() => document.fonts.ready);
}

test('workflow tabs share a centreline with their row and meet its bottom rule', async ({ page }) => {
  await openBook(page, 1366);
  for (const width of [1366, 961, 960, 760, 560, 390]) {
    await page.setViewportSize({ width, height: 768 });
    await expect.poll(() => page.getByTestId('top-bar').evaluate((bar) => {
      const view = bar.querySelector('[data-testid="canvas-view-switch"]')!.getBoundingClientRect();
      const row = bar.querySelector('[role="tablist"]')!.getBoundingClientRect();
      const centre = (box: DOMRect) => box.y + box.height / 2;
      const reference = view.bottom <= row.top ? row : view;
      return [...bar.querySelectorAll('[role="tab"]')].every((el) => {
        const rect = el.getBoundingClientRect();
        return Math.abs(centre(rect) - centre(reference)) <= 0.5 &&
          Math.abs(rect.bottom - bar.getBoundingClientRect().bottom) <= 0.5;
      });
    }), { message: `workflow alignment at ${width}px` }).toBe(true);
  }
});

test('dialog fields and exits use one action height and preview choices stay put on selection', async ({ page }) => {
  await openBook(page, 1366);
  await dismissVisibleNotices(page);
  await page.getByTestId('btn-more-typeset-options').click();
  const dialog = page.getByTestId('typeset-craft-dialog');
  const close = dialog.getByTestId('book-options-close');
  await expect(close).toBeVisible();
  await expect(close).toHaveAttribute('data-q-variant', 'secondary');
  const height = (await close.boundingBox())!.height;
  for (const slot of ['select', 'number-input']) {
    const field = dialog.locator(`[data-q-slot="${slot}"]:visible`).first();
    await expect(field).toBeVisible();
    expect((await field.boundingBox())!.height, slot).toBe(height);
  }
  const choices = dialog.getByTestId('book-preview-mode').getByRole('radio');
  const positions = () => choices.evaluateAll((items) => items.map((item) => {
    const rect = item.getBoundingClientRect();
    return [rect.x, rect.width];
  }));
  const before = await positions();
  expect(before.length).toBeGreaterThan(1);
  for (const choice of await choices.all()) {
    await choice.click();
    await expect(choice).toBeChecked();
    expect(await positions()).toEqual(before);
  }
});

test.describe('narrow touch dialogs', () => {
  test.use({ hasTouch: true });

  test('landscape keeps the title, history and settings together above the workflow row', async ({ page }) => {
    await openBook(page, 760);
    const bar = page.getByTestId('top-bar');
    for (const width of [667, 568, 561]) {
      await page.setViewportSize({ width, height: 320 });
      await expect.poll(() => bar.evaluate((header) => {
        const rect = (name: string) => header.querySelector(`[data-testid="${name}"]`)!.getBoundingClientRect();
        const title = rect('project-title');
        const settings = rect('btn-settings');
        return title.width >= 80 && settings.top < title.bottom &&
          rect('btn-redo').right <= rect('canvas-view-switch').left &&
          header.scrollWidth <= header.clientWidth;
      }), { message: `landscape at ${width}px` }).toBe(true);
    }
  });

  for (const width of [390, 1366]) {
    test(`a carried confirmation leaves settings reachable from a ${width}px start`, async ({ page }) => {
      await openBook(page, width);
      await expect(page.getByTestId('toast-ok')).toBeVisible();
      await page.getByTestId('ribbon-tab-print').tap();
      await page.getByTestId('ribbon-impose-page-paper').tap();
      if (width > 390) {
        await expect(page.getByTestId('toast-ok')).toBeVisible();
        await page.setViewportSize({ width: 390, height: 844 });
      }
      // Cell alignment sits low in Page & Paper, so the pane scrolls to it, as a reader would.
      const field = page.getByTestId('select-page-positioning');
      await field.scrollIntoViewIfNeeded();
      await expect(field).toBeInViewport();
      // A click alone would silently wait for an obstructing notice to expire.
      await expect.poll(() => field.evaluate((button) => {
        const r = button.getBoundingClientRect();
        return button.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
      }), { timeout: 1000 }).toBe(true);
    });
  }

  for (const locale of ['de', 'fr']) {
    test(`preset choices, migration options and group members use the available width in ${locale}`, async ({ page }) => {
      await page.addInitScript((value) => localStorage.setItem('quire.locale', value), locale);
      await openBook(page, 320);
      await dismissVisibleNotices(page);
      const openTool = async (tab: string, action: string) => {
        await page.getByTestId(`ribbon-tab-${tab}`).tap();
        await page.getByTestId(`ribbon-${action}`).tap();
      };
      const expectWholeLabels = async (id: string, selector: string) => {
        const labels = page.getByTestId(id).locator(selector);
        await expect(labels.first()).toBeVisible();
        expect(await labels.evaluateAll((els) => els.filter((e) => e.scrollWidth > e.clientWidth + 1)
          .map((e) => e.textContent))).toEqual([]);
      };

      await openTool('file', 'style-presets');
      const mode = page.getByTestId('preset-mode-control');
      const choices = mode.getByRole('radio');
      await expect(choices).toHaveCount(2);
      const left = (await choices.first().boundingBox())!;
      const right = (await choices.last().boundingBox())!;
      const track = (await mode.boundingBox())!;
      expect(Math.abs(left.width - right.width)).toBeLessThanOrEqual(1);
      expect(Math.abs((left.x - track.x) - (track.x + track.width - right.x - right.width))).toBeLessThanOrEqual(1);
      const cancel = page.getByTestId('preset-dialog-close');
      const download = page.getByTestId('preset-export-submit');
      expect((await cancel.boundingBox())!.y).toBe((await download.boundingBox())!.y);
      await cancel.tap();

      await openTool('file', 'replace-source');
      await expectWholeLabels('replace-source-dialog', '[data-slot="select-value"]');
      await page.keyboard.press('Escape');
      await openTool('manuscript', 'organize');
      await page.getByTestId('organize-check-1').tap();
      await page.getByTestId('organize-group').tap();
      await expectWholeLabels('group-node-picker', '[data-q-slot="checkbox"] > span');
      const members = page.locator('[data-testid^="group-member-"]');
      await members.nth(1).tap();
      await expect(members.nth(1)).toBeChecked();
    });
  }
});
