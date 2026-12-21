import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import {
  chooseSectionAction, dismissVisibleNotices, importEpubFromWelcome, openStudio, openTab, settleAnimations,
} from './helpers';

async function audit(page: Page) {
  await dismissVisibleNotices(page);
  await settleAnimations(page);
  const report = await page.evaluate(() => window.__quireAgent.auditLayout());
  for (const key of ['clippedControls', 'horizontalOverflows', 'contrastIssues', 'overlappingControls',
    'occludedControls', 'runtimeErrors'] as const) {
    expect(report[key], key).toEqual([]);
  }
}

for (const width of [1366, 390]) {
  test.describe(`Manuscript at ${width}px`, () => {
    const phone = width === 390;
    const viewport = { width, height: phone ? 844 : 768 };
    test.use({ hasTouch: phone });

    test('the editor and the title slip enter a deletion-only selection that ends on Escape, clear, delete or navigation', async ({ page }) => {
      const id = (s: string) => page.getByTestId(s);
      await openStudio(page, viewport);
      await id('input-import-file').setInputFiles({
        name: 'seas.md', mimeType: 'text/markdown',
        buffer: Buffer.from('# Sea\n\nOne\n\nTwo\n\nThree\n\nFour\n\n# Shore\n\nFive'),
      });
      await id('view-mode-edit').click();
      const card = id('block-card-1-0');
      const checks = id('text-edit-view').getByRole('checkbox');
      await expect(card).toBeVisible();
      await dismissVisibleNotices(page);
      await expect(checks).toHaveCount(0);
      await card.hover();
      if (phone) {
        expect(await card.evaluate((el) => {
          const style = getComputedStyle(el);
          return style.paddingInlineStart === style.paddingInlineEnd;
        })).toBe(true);
        await expect(id('edit-block-1-0')).toHaveCSS('pointer-events', 'none');
        await id('block-prose-1-0').tap();
      } else {
        await expect(card.getByRole('button')).toHaveCount(2);
        await id('edit-block-1-0').click();
      }
      const toolbar = id(phone ? 'phone-key-bar' : 'block-edit-bar-1-0');
      await toolbar.getByTestId('block-actions-1-0').click();
      await id('keep-with-next-1-0').click();
      await id('cancel-block-1-0').click();
      await id('keep-pin-1-0').click();
      await expect(id('keep-pin-1-0')).toHaveCount(0);
      await id('block-prose-1-0').click();
      await toolbar.getByTestId('block-actions-1-0').click();
      await id('select-blocks-1-0').click();
      await expect(checks).toHaveCount(4);
      await expect(checks.first()).toBeChecked();
      await checks.nth(1).click();
      await expect(id('text-pill')).toContainText('2 selected');
      await expect(id('btn-delete-selected-blocks')).toHaveText('Delete (2)');
      await expect(id('text-pill').getByRole('button')).toHaveCount(2);
      await audit(page);
      await page.keyboard.press('Escape');
      await expect(checks).toHaveCount(0);
      const select = async () => {
        await id('slip-section-menu').click();
        await id('section-menu-selectBlocks-1').click();
        await expect(id('btn-delete-selected-blocks')).toBeDisabled();
      };
      await select();
      await checks.first().click();
      await checks.last().click({ modifiers: ['Shift'] });
      await expect(id('btn-delete-selected-blocks')).toHaveText('Delete (4)');
      await id('block-prose-1-1').click({ modifiers: ['Shift'] });
      await expect(id('btn-delete-selected-blocks')).toHaveText('Delete (1)');
      await expect(checks.first()).toBeChecked();
      expect(await page.evaluate(() => window.getSelection()?.toString())).toBe('');
      await id('btn-clear-selected-blocks').click();
      await expect(checks).toHaveCount(0);
      await select();
      await checks.first().click();
      await checks.nth(2).click();
      await id('btn-delete-selected-blocks').click();
      await expect(id('block-prose-1-0')).toHaveText('Two');
      await expect(id('block-prose-1-1')).toHaveText('Four');
      await expect(checks).toHaveCount(0);
      await select();
      await checks.first().click();
      await id('seam-open-next').click();
      await id('text-prev-chapter').click();
      await expect(id('slip-title')).toHaveText('Sea');
      await expect(checks).toHaveCount(0);
    });

    test('Organize filters, renames, switches print inclusion, groups siblings and hands off to Text and Split Books', async ({ page }) => {
      const id = (s: string) => page.getByTestId(s);
      const book = buildSampleEpub({ chapters: 6, paragraphsPerChapter: 3, title: 'North', includeBoilerplate: true });
      await openStudio(page, viewport);
      await importEpubFromWelcome(page, 'north.epub', book, 'North');
      const open = async () => {
        await openTab(page, 'manuscript');
        await id('ribbon-organize').click();
        await expect(id('organize-row-2')).toBeVisible();
      };
      const filter = async (value: string) => {
        if (phone) await id('organize-filter').click();
        await id(`organize-filter-${value}`).click();
      };
      if (!phone) await chooseSectionAction(page, 5, 'startBook');
      await open();
      if (!phone) await expect(id('organize-book-2')).toBeVisible();
      await audit(page);
      await filter('boilerplate');
      await expect(id('organize-list')).toContainText('Gutenberg');
      await filter('lowDpi');
      await expect(id('organize-list')).toContainText('Folio 1');
      await filter('all');
      await id('organize-search').fill('folio 2');
      await expect(id('organize-title-3')).toContainText('Folio 2');
      await id('organize-title-3').click();
      const input = id('organize-input-3');
      await input.fill('Discard this');
      await input.press('Escape');
      await expect(id('organize-title-3')).toContainText('Folio 2');
      await id('organize-title-3').click();
      await input.fill('Estuary');
      await input.press('Enter');
      await id('organize-search').fill('');
      await expect(id('organize-title-3')).toHaveText('Estuary');
      for (const [kind, label] of [['front_matter', 'Front Matter'], ['chapter', 'Chapter']]) {
        await id('organize-kind-3').click();
        await id(`organize-kind-3-${kind}`).click();
        await expect(id('organize-kind-3')).toContainText(label);
      }
      await id('organize-print-3').click();
      await expect(id('organize-print-3')).not.toBeChecked();
      await filter('excluded');
      await expect(id('organize-list')).toContainText('Estuary');
      await id('organize-print-3').click();
      await filter('all');
      await id('organize-check-2').click();
      await id('organize-check-4').click();
      await expect(id('organize-group')).toBeDisabled();
      await audit(page);
      await id('organize-clear').click();
      await id('organize-check-2').click();
      await id('organize-check-4').click({ modifiers: ['Shift'] });
      await expect(id('organize-group')).toHaveText('Group Selected…');
      await id('organize-group').click();
      await expect(id('group-node-picker').getByRole('checkbox', { checked: true })).toHaveCount(3);
      await id('group-member-4').click();
      await id('group-member-2').click({ modifiers: ['Shift'] });
      await expect(id('group-node-picker').getByRole('checkbox', { checked: true })).toHaveCount(0);
      await id('group-member-4').click({ modifiers: ['Shift'] });
      await id('group-title-input').fill('The River');
      await id('confirm-group-nodes').click();
      await expect(id('group-nodes-dialog')).toBeHidden();
      await open();
      await expect(id('organize-list')).toContainText('The River');
      const toggle = page.getByTestId(/^organize-toggle-/);
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
      await toggle.click();
      await expect(id('organize-check-3')).toHaveCount(0);
      await id('organize-search').fill('Estuary');
      await expect(id('organize-row-3')).toContainText('The River ›');
      await id('organize-search').fill('');
      await toggle.click();
      await expect(id('organize-check-3')).toBeVisible();
      await audit(page);
      await page.getByTestId(/^organize-ungroup-/).click();
      await expect(id('organize-list')).not.toContainText('The River');
      await id('organize-open-3').click();
      await expect(id('organize-dialog')).toBeHidden();
      await expect(id('slip-title')).toHaveText('Estuary');
      await expect(id('text-edit-scroll')).toBeFocused();
      await open();
      await id('organize-split-books').click();
      await expect(id('organize-dialog')).toBeHidden();
      await expect(id('split-books-dialog')).toBeVisible();
    });
  });
}

test('bulk print changes apply to the chosen leaves together, and merge needs one eligible chapter', async ({ page, runtimeErrors }) => {
  runtimeErrors.allow(/status of 400 \(Bad Request\) \(\S+\/api\/set-nodes-excluded\)$/);
  const id = (s: string) => page.getByTestId(s);
  const studio = await openStudio(page);
  await importEpubFromWelcome(page, 'north.epub', buildSampleEpub({ chapters: 5, title: 'North' }), 'North');
  await chooseSectionAction(page, 2, 'startBook');
  await openTab(page, 'manuscript');
  await id('ribbon-organize').click();
  await expect(id('organize-book-2')).toBeVisible();
  await id('organize-check-2').click();
  await expect(id('organize-merge')).toBeDisabled();
  await id('organize-check-3').click();
  await expect(id('organize-merge')).toBeDisabled();
  // Chapter 1 is the whole of Book 1. A refusal must leave both books and the selection intact.
  await id('organize-check-1').click();
  await id('organize-exclude').click();
  await expect(studio).toHaveAttribute('data-quire-last-toast', /Each book needs a chapter/);
  for (const n of [1, 2, 3]) {
    await expect(id(`organize-print-${n}`)).toBeChecked();
    await expect(id(`organize-check-${n}`)).toBeChecked();
  }
  await id('organize-check-1').click();
  await id('organize-exclude').click();
  await expect(studio).toHaveAttribute('data-quire-last-toast', 'Excluded 2 chapters from print');
  for (const n of [2, 3]) {
    await expect(id(`organize-print-${n}`)).not.toBeChecked();
    await id(`organize-check-${n}`).click();
  }
  await id('organize-include').click();
  for (const n of [2, 3]) await expect(id(`organize-print-${n}`)).toBeChecked();
  const order = await id('organize-list').locator('[data-testid^="organize-book-"], [data-testid^="organize-row-"]')
    .evaluateAll((rows) => rows.map((row) => row.getAttribute('data-testid')));
  expect(order.indexOf('organize-book-2')).toBe(order.indexOf('organize-row-2') - 1);
  await id('organize-check-3').click();
  await expect(id('organize-merge')).toBeEnabled();
  await id('organize-merge').click();
  await expect(id('organize-row-3')).toHaveCount(0);
  await expect(id('organize-clear')).toHaveCount(0);
});

for (const locale of ['en', 'fr', 'de']) {
  test(`Organize keeps its filters, rows and bulk actions reachable in ${locale}`, async ({ page }) => {
    await page.addInitScript((lang) => localStorage.setItem('quire.locale', lang), locale);
    await openStudio(page);
    await importEpubFromWelcome(page, 'north.epub', buildSampleEpub({ chapters: 6, title: 'North' }), 'North');
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-organize').click();
    await page.getByTestId('organize-check-1').click();
    await page.getByTestId('organize-check-2').click();
    await expect(page.getByTestId('organize-group')).toBeEnabled();
    for (const width of [1366, 1024, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 768 });
      for (const theme of ['light', 'dark']) {
        await page.evaluate((value) => { document.documentElement.dataset.theme = value; }, theme);
        await audit(page);
      }
    }
  });
}

test('keyboard access to block actions and Organize keeps a pending text edit safe', async ({ page }) => {
  const id = (s: string) => page.getByTestId(s);
  await openStudio(page);
  await importEpubFromWelcome(page, 'draft.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await openTab(page, 'manuscript');
  await id('edit-block-1-0').focus();
  await page.keyboard.press('Tab');
  await expect(id('block-actions-1-0')).toBeFocused();
  await expect(id('block-actions-1-0').locator('..')).toHaveCSS('opacity', '1');
  await page.keyboard.press('Enter');
  await expect(id('select-blocks-1-0')).toBeVisible();
  await page.keyboard.press('Escape');
  await id('block-prose-1-0').click();
  await id('block-editor-1-0').fill('Draft by the river');
  await id('block-actions-1-0').click();
  await expect(id('delete-block-1-0')).toBeDisabled();
  await page.keyboard.press('Escape');
  await id('btn-command-palette').click();
  await id('command-palette-input').fill('organize');
  await expect(id('palette-item-group-nodes')).toBeVisible();
  await id('palette-item-organize').click();
  await id('organize-check-2').click();
  await expect(id('organize-merge')).toBeDisabled();
  await expect(id('organize-merge')).toHaveAttribute('data-q-tip', /drafts/);
  await id('organize-close').click();
  await expect(id('block-editor-1-0')).toHaveValue('Draft by the river');
});

test.describe('Figure actions on touch screens', () => {
  test.use({ hasTouch: true });
  test('a figure has a direct path to Illustrations without hovering', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'art.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await page.getByTestId('view-mode-edit').tap();
    const figure = page.locator('[data-block-kind="image"]').first();
    await figure.getByTestId(/^block-actions-/).tap();
    await expect(page.getByRole('menuitem')).toHaveText([
      'Frame in Illustrations…', 'Keep with next', 'Select blocks…', 'Delete block',
    ]);
    await page.getByTestId(/^open-image-block-/).tap();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
  });
});

test('opening a chapter beyond the navigator window makes its Section Menu available', async ({ page }) => {
  const id = (s: string) => page.getByTestId(s);
  await openStudio(page);
  const book = buildSampleEpub({ title: 'Beyond the window', chapters: 500, paragraphsPerChapter: 1 });
  await importEpubFromWelcome(page, 'long.epub', book, 'Beyond the window');
  await openTab(page, 'manuscript');
  await id('ribbon-organize').click();
  await id('organize-search').fill('Folio 500');
  await id('organize-open-500').click();
  await expect(id('slip-title')).toContainText('Folio 500');
  await id('slip-section-menu').click();
  await expect(id('section-menu-selectBlocks-500')).toBeVisible();
  await expect(id('section-menu-group-500')).toBeVisible();
  await expect(id('section-menu-merge-500')).toContainText('Folio 499');
  await page.keyboard.press('Escape');
  await page.keyboard.press('Control+k');
  await id('command-palette-input').fill('rename');
  await id('palette-item-rename-node').click();
  await expect(id('rename-node-title')).toHaveValue('Chapter 500: Folio 500');
});
