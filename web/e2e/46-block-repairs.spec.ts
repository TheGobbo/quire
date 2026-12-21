import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, openStudio, openTab } from './helpers';

test('spacing warnings open the precise paragraph in another chapter', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const studio = await openStudio(page);
  const glued = 'theoldmanwalkedalongthelongriverbank';
  const paragraphs = Array.from({ length: 48 }, (_, i) => `The boat reached landing ${i + 1}.`);
  paragraphs[29] = `Before sunrise ${glued} again.`;
  paragraphs[44] = 'At the end.Next came a quiet morning.';
  await id('input-import-file').setInputFiles({
    name: 'river.md', mimeType: 'text/markdown',
    buffer: Buffer.from(['# North', 'In the night.', '# South', ...paragraphs].join('\n\n')),
  });
  await expect(id('preview-svg-page-1')).toBeVisible();
  await expect(studio).toHaveAttribute('data-quire-busy', '');
  await openTab(page, 'design');
  await id('ribbon-compile-book').click();
  await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready');
  await id('status-warnings').click();
  await expect(page.getByText('Text Checks', { exact: true })).toBeVisible();
  for (const [index, title, sample] of [
    [29, 'Unusually long word', glued], [44, 'Possible missing space', 'end.Next'],
  ] as const) {
    const row = page.getByTestId(/^inspector-warning-\d+$/).filter({ hasText: title });
    await expect(row).toContainText(sample);
    await row.getByTestId(/^inspector-warning-text-/).click();
    await expect(id(`block-card-2-${index}`)).toHaveClass(/Focused/);
    await expect(id(`block-prose-2-${index}`)).toBeInViewport();
    await expect(id(`block-prose-2-${index}`)).toHaveText(paragraphs[index]);
  }
});

test('paragraph repairs respect plain Unicode carets, drafts and separate undo steps', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const original = 'A 🛶 canoe drifts downstream.';
  await id('input-import-file').setInputFiles({
    name: 'canoe.md', mimeType: 'text/markdown',
    buffer: Buffer.from(`# Crossing\n\nEarly morning.\n\n${original}\n\nEvening.`),
  });
  await id('view-mode-edit').click();
  await dismissVisibleNotices(page);
  const menu = id('block-actions-1-1');
  const split = id('split-paragraph-1-1');
  const editor = id('block-editor-1-1');
  await id('block-prose-1-1').click();
  await editor.press('Home');
  await menu.click();
  await expect(split).toBeDisabled();
  await expect(id('join-paragraph-1-1')).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(editor).toBeVisible();
  await editor.press('Control+End');
  await menu.click();
  await expect(split).toBeDisabled();
  await page.keyboard.press('Escape');
  await id('block-format-markup-1-1').click();
  await menu.click();
  await expect(split).toBeDisabled();
  await page.keyboard.press('Escape');
  await id('block-format-plain-1-1').click();
  await editor.fill('An unsaved change.');
  await menu.click();
  await expect(split).toBeDisabled();
  await expect(id('join-paragraph-1-1')).toBeDisabled();
  const reason = 'Apply or discard text drafts first';
  await expect(id('join-paragraph-1-1')).toContainText(reason);
  await split.hover();
  await expect(split).toContainText(reason);
  await expect(split).not.toHaveAttribute('data-q-tip');
  await expect(id('hover-tooltip')).toBeHidden();
  await page.keyboard.press('Escape');
  await editor.fill(original);
  await editor.press('Home');
  await editor.evaluate((el: HTMLTextAreaElement) => {
    const caret = el.value.indexOf('drifts');
    el.setSelectionRange(caret, caret);
  });
  await menu.click();
  await expect(split).toBeEnabled();
  await split.click();
  await expect(id('block-prose-1-1')).toHaveText('A 🛶 canoe');
  await expect(id('block-prose-1-2')).toHaveText('drifts downstream.');
  await expect(id('block-actions-1-2')).toBeFocused();
  await page.keyboard.press('Enter');
  await id('join-paragraph-1-2').click();
  await expect(id('block-prose-1-1')).toHaveText(original);
  await expect(menu).toBeFocused();
  await id('toast-ok').filter({ hasText: 'Paragraphs joined' }).getByTestId('toast-action-ok').click();
  await expect(id('block-prose-1-2')).toHaveText('drifts downstream.');
  await id('btn-undo').click();
  await expect(id('block-prose-1-1')).toHaveText(original);
  await expect(id('block-prose-1-2')).toHaveText('Evening.');
});

test('splitting at the end of a loaded window after a layout edit reveals the new paragraph', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  const lines = Array.from({ length: 100 }, (_, i) => `Upstream downstream ${i}.`);
  await id('input-import-file').setInputFiles({
    name: 'long.md', mimeType: 'text/markdown',
    buffer: Buffer.from(['# Long chapter', ...lines].join('\n\n')),
  });
  await id('view-mode-edit').click();
  await dismissVisibleNotices(page);
  await id('block-prose-1-79').click();
  await id('block-actions-1-79').click();
  await id('keep-with-next-1-79').click();
  await expect(page.getByText('Block will stay attached to the following block')).toBeVisible();
  await id('block-editor-1-79').evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(8, 8));
  await id('block-actions-1-79').click();
  await id('split-paragraph-1-79').click();
  await expect(id('block-prose-1-79')).toHaveText('Upstream');
  await expect(id('block-prose-1-80')).toHaveText('downstream 79.');
  await expect(id('block-prose-1-80')).toBeInViewport();
});

test('figure arrows follow the image, change direction at boundaries and undo', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importEpubFromWelcome(page, 'art.epub', buildSampleEpub({ paragraphsPerChapter: 1 }), 'The Bindery Chronicles');
  await id('view-mode-edit').click();
  await dismissVisibleNotices(page);
  await id('figure-up-1-1').press('Enter');
  await expect(id('figure-up-1-0')).toBeDisabled();
  await expect(id('block-prose-1-1')).toContainText('opening line');
  await expect(id('figure-down-1-0')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(id('image-block-card-1-1')).toContainText('Bindery Crest');
  await expect(id('figure-down-1-1')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(id('figure-down-1-2')).toBeDisabled();
  await expect(id('figure-up-1-2')).toBeFocused();
  await id('block-card-1-2').hover();
  await id('block-actions-1-2').click();
  await expect(page.getByRole('menu')).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Move image/ })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await id('btn-undo').click();
  await expect(id('figure-down-1-1')).toBeEnabled();
  await id('btn-undo').click();
  await expect(id('figure-up-1-0')).toBeDisabled();
});

test.describe('touch manuscript', () => {
  test.use({ hasTouch: true });
  test('keyboard access to the block menu leaves phone prose in place', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'art.epub', buildSampleEpub({ paragraphsPerChapter: 1 }), 'The Bindery Chronicles');
    await page.getByTestId('view-mode-edit').click();
    await dismissVisibleNotices(page);
    const prose = page.getByTestId('block-prose-1-0');
    const before = await prose.boundingBox();
    const edit = page.getByTestId('edit-block-1-0');
    const menu = page.getByTestId('block-actions-1-0');
    await edit.focus();
    await page.keyboard.press('Tab');
    await expect(menu).toBeFocused();
    await expect(edit).toHaveCSS('opacity', '0');
    await expect(menu).toHaveCSS('opacity', '1');
    expect(await prose.boundingBox()).toEqual(before);
    await page.keyboard.press('Enter');
    await expect(page.getByRole('menu')).toBeVisible();
    await expect(menu).toHaveCSS('opacity', '1');
    expect(await prose.boundingBox()).toEqual(before);
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('figure-up-1-1')).toBeVisible();
    await expect(page.getByTestId('figure-down-1-1')).toBeVisible();
  });
});
