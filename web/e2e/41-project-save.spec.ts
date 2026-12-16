import { buildSampleEpub } from './fixtures';
import {
  closeTutorialGuide, dismissVisibleNotices, importEpubFromWelcome, openStudio, readDownloadBuffer,
  readDraftMetas, settleEdit, waitForDraftSaved,
} from './helpers';
import { whilePending } from './pendingOperation';
import { expect, type Page, test } from './test';

const title = 'A working copy';
const book = buildSampleEpub({ title, openingParagraph: 'Original', chapters: 2, paragraphsPerChapter: 3 });
const confirmation = /Saved in this browser|Saved .+ to the Local Bookshelf/;

async function openText(page: Page) {
  await openStudio(page);
  await importEpubFromWelcome(page, 'proof.epub', book, title);
  await page.getByTestId('view-mode-edit').click();
  await page.getByTestId('block-prose-1-0').click();
  return page.getByTestId('block-editor-1-0');
}

async function reopenOnlyBook(page: Page, expected: string) {
  const entries = page.locator('[data-testid^="welcome-shelf-open-"]');
  await expect(entries).toHaveText([title]);
  await entries.click();
  await page.getByTestId('view-mode-edit').click();
  await expect(page.getByTestId('block-prose-1-0')).toHaveText(expected);
}

test('File Save and the ribbon shortcut update the same working copy and leave Undo intact', async ({ page }, info) => {
  const id = (name: string) => page.getByTestId(name);
  const editor = await openText(page);
  const save = id('ribbon-save');
  await editor.fill('First correction');
  await id('ribbon-tab-file').click();
  await expect(save).toHaveAccessibleName('Save');
  await save.click();
  await expect(id('toast-stack')).toContainText(confirmation);
  expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry())).toMatchObject({
    hasUnsavedChanges: false, textDraftCount: 0,
  });
  await editor.press('Escape');
  await expect(id('block-prose-1-0')).toHaveText('First correction');
  await dismissVisibleNotices(page);
  await id('btn-undo').click();
  await expect(id('block-prose-1-0')).toHaveText('Original');
  await id('btn-redo').click();
  await expect(id('block-prose-1-0')).toHaveText('First correction');

  await id('block-prose-1-0').click();
  await editor.fill('Second correction');
  await editor.press('Control+Enter');
  await expect(id('block-prose-1-0')).toHaveText('Second correction');
  await expect(id('toast-stack')).not.toContainText(confirmation);
  if (info.project.name === 'local-native') {
    expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().hasUnsavedChanges)).toBe(true);
  }
  await id('ribbon-tab-file').click();
  await save.press('Meta+s');
  await expect(id('toast-stack')).toContainText(confirmation);
  await id('ribbon-close-book').click();
  await reopenOnlyBook(page, 'Second correction');
});

test('Save includes a focused ribbon measurement before or after Enter', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importEpubFromWelcome(page, 'proof.epub', book, title);
  for (const [field, value, pressEnter, shortcut] of [
    ['input-margin-inner', '22', true, 'Control+s'],
    ['input-font-size', '12.5', false, 'Meta+s'],
  ] as const) {
    await id('ribbon-tab-typeset').click();
    await id(field).fill(value);
    if (pressEnter) await id(field).press('Enter');
    await expect(id(field)).toBeFocused();
    await id(field).press(shortcut);
    await expect(id('toast-stack')).toContainText(confirmation);
    await expect(id(field)).toBeFocused();
    await id('btn-close-book-home').click();
    const entry = page.locator('[data-testid^="welcome-shelf-open-"]');
    await expect(entry).toHaveText([title]);
    await entry.click();
    await id('ribbon-tab-typeset').click();
    await expect(id(field)).toHaveValue(value);
    await dismissVisibleNotices(page);
  }
});

test('only a fresh unmodified Save shortcut in the book may apply text', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const editor = await openText(page);
  await editor.fill('Still a draft');
  const prevented = await editor.evaluate((target) =>
    [{ repeat: true }, { isComposing: true }, { shiftKey: true }, { altKey: true }, { metaKey: true }]
      .map((options) => !target.dispatchEvent(new KeyboardEvent('keydown', {
        bubbles: true, cancelable: true, ctrlKey: true, key: 's', ...options,
      }))),
  );
  expect(prevented).toEqual([true, false, false, false, false]);
  await id('ribbon-tab-edit').click();
  await id('ribbon-find-replace').click();
  const find = id('input-find-text');
  await find.fill('Still');
  await find.press('Control+s');
  await expect(find).toBeFocused();
  await id('btn-quick-find-close').click();
  await id('btn-close-book-home').click();
  await expect(id('replace-book-review')).toBeVisible();
  await expect(id('toast-stack')).not.toContainText(confirmation);
  await page.keyboard.press('Escape');
  await expect(editor).toHaveValue('Still a draft');
});

test('Home waiting for Save leaves a newer Combine form intact', async ({ page }, info) => {
  const id = (name: string) => page.getByTestId(name);
  const editor = await openText(page);
  if (info.project.name === 'browser-wasm') await waitForDraftSaved(page, title);
  await whilePending(page, 'save', () => editor.press('Control+s'), async () => {
    await id('btn-close-book-home').click();
    await id('input-import-file').setInputFiles(['part1.epub', 'part2.epub'].map((name) => ({
      name, mimeType: 'application/epub+zip', buffer: book,
    })));
    await id('combine-title-input').fill('New collection');
  });
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-last-toast', confirmation);
  await expect(id('combine-title-input')).toHaveValue('New collection');
  await expect(id('project-title')).toHaveText(title);
});

test('the palette distinguishes project Save from a portable copy that omits drafts', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const editor = await openText(page);
  await editor.fill('From the palette');
  await id('btn-command-palette').click();
  await id('command-palette-input').fill('download copy');
  await expect(id('palette-item-download-copy')).toContainText('1 unsaved text draft is not included');
  await id('command-palette-input').fill('save');
  await id('palette-item-save').click();
  await expect(id('toast-stack')).toContainText(confirmation);
  await id('btn-close-book-home').click();
  await reopenOnlyBook(page, 'From the palette');
});

test('Save keeps rejected and other drafts available for review before leaving', async ({ page, runtimeErrors }) => {
  runtimeErrors.allow(/422|canonical markup|non-canonical/i);
  const id = (name: string) => page.getByTestId(name);
  const first = await openText(page);
  await id('block-format-markup-1-0').click();
  const invalid = 'A <strong>non-canonical</strong> paragraph.';
  await first.fill(invalid);
  await first.press('Control+s');
  await expect(id('block-error-1-0')).toBeVisible();
  await expect(first).toHaveValue(invalid);
  await id('block-prose-1-1').click();
  const second = id('block-editor-1-1');
  await second.fill('Other paragraph');
  await second.press('Meta+s');
  await expect(id('toast-action-warn').last()).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount)).toBe(1);
  await second.press('Escape');
  await expect(id('block-prose-1-1')).toHaveText('Other paragraph');
  await expect(id('toast-stack')).not.toContainText(confirmation);
  await id('view-mode-spread').click();
  await id('btn-close-book-home').click();
  const dialog = id('replace-book-confirm');
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Control+s');
  await expect(dialog).toBeVisible();
  await id('replace-book-review').click();
  await expect(dialog).toBeHidden();
  await expect(first).toHaveValue(invalid);
  await expect(first).toBeFocused();
  await first.fill('Corrected');
  await first.press('Control+s');
  await expect(id('toast-stack')).toContainText(confirmation);
  await id('btn-close-book-home').click();
  await reopenOnlyBook(page, 'Corrected');
  await expect(id('block-prose-1-1')).toHaveText('Other paragraph');
});

async function applyCorrection(page: Page) {
  const editor = page.getByTestId('block-editor-1-0');
  await editor.fill('Ready for binding');
  await editor.press('Meta+Enter');
  await expect(page.getByTestId('block-prose-1-0')).toHaveText('Ready for binding');
}

test('opening the sample keeps the edited book with at most one confirmation', async ({ page }, info) => {
  const id = (name: string) => page.getByTestId(name);
  await openText(page);
  await applyCorrection(page);
  await id('ribbon-tab-file').click();
  await id('ribbon-tutorial-book').click();
  if (info.project.name === 'local-native') {
    await expect(id('replace-book-save')).toBeEnabled();
    await id('replace-book-save').click();
  }
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
  await closeTutorialGuide(page);
  await id('btn-close-book-home').click();
  await page.locator('[data-testid^="welcome-shelf-open-"]').filter({ hasText: title }).click();
  await id('view-mode-edit').click();
  await expect(id('block-prose-1-0')).toHaveText('Ready for binding');
});

async function retryExit(page: Page) {
  const save = page.getByTestId('replace-book-save');
  await expect(save).toBeEnabled();
  expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().hasUnsavedChanges)).toBe(true);
  await expect(page.getByTestId('toast-stack')).not.toContainText(confirmation);
  await save.click();
  await expect(page.getByTestId('replace-book-confirm')).toBeHidden();
}

test('Close waits for a successful retry after browser storage refuses the write', async ({ page }, info) => {
  test.skip(info.project.name !== 'browser-wasm', 'Exercises the browser working copy');
  await openText(page);
  await waitForDraftSaved(page, title);
  const unblock = await page.evaluateHandle(() => {
    const transaction = IDBDatabase.prototype.transaction;
    IDBDatabase.prototype.transaction = function (...args) {
      if (this.name === 'quire-browser-drafts' && args[1] === 'readwrite') {
        throw new DOMException('Storage full', 'QuotaExceededError');
      }
      return transaction.apply(this, args);
    };
    return () => { IDBDatabase.prototype.transaction = transaction; };
  });
  try {
    await applyCorrection(page);
    await page.getByTestId('btn-close-book-home').click();
    await expect(page.getByTestId('replace-book-confirm')).toBeVisible();
  } finally {
    await unblock.evaluate((restore) => restore());
    await unblock.dispose();
  }
  await retryExit(page);
  await reopenOnlyBook(page, 'Ready for binding');
});

test('a lost checkpoint reply preserves recovery and the pending switch until a confirmed retry', async ({
  page, runtimeErrors,
}, info) => {
  test.skip(info.project.name !== 'local-native', 'Drops an actual Bookshelf reply');
  runtimeErrors.allow(/net::ERR_CONNECTION_RESET/);
  const id = (name: string) => page.getByTestId(name);
  await openText(page);
  await settleEdit(page, title, () => applyCorrection(page));
  const recovery = await readDraftMetas(page);
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  let committed = false;
  await page.route('**/mcp', async (route) => {
    const req = route.request();
    if (committed || req.method() !== 'POST' || req.postDataJSON().params?.name !== 'save_to_bookshelf') {
      return route.continue();
    }
    const response = await route.fetch();
    committed = (await response.json()).result.isError === false;
    await gate;
    await route.abort('connectionreset');
  });
  const incoming = 'Next proof';
  await id('input-import-file').setInputFiles({
    name: 'next.epub', mimeType: 'application/epub+zip', buffer: buildSampleEpub({ title: incoming }),
  });
  const save = id('replace-book-save');
  try {
    await save.click();
    await expect.poll(() => committed).toBe(true);
    await expect(save).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(id('replace-book-confirm')).toBeVisible();
    await expect(id('project-title')).toHaveText(title);
  } finally {
    release();
  }
  await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().lastError)).toBeTruthy();
  expect(await readDraftMetas(page)).toEqual(recovery);
  await retryExit(page);
  await expect(id('project-title')).toHaveText(incoming);
  await id('btn-close-book-home').click();
  await reopenOnlyBook(page, 'Ready for binding');
});

test('a stale tab can back up its own text without overwriting the newer Bookshelf revision', async ({
  page, context,
}, info) => {
  test.skip(info.project.name !== 'local-native', 'Two sessions editing the same local book');
  const id = (name: string) => page.getByTestId(name);
  const editor = await openText(page);
  await editor.press('Escape');
  await id('ribbon-tab-file').click();
  await id('ribbon-save').click();
  await expect(id('toast-stack')).toContainText(confirmation);

  const peer = await context.newPage();
  try {
    await openStudio(peer);
    await reopenOnlyBook(peer, 'Original');
    await peer.getByTestId('block-prose-1-0').click();
    await applyCorrection(peer);
    await peer.getByTestId('btn-close-book-home').click();
    await peer.getByTestId('replace-book-save').click();
    await expect(peer.getByTestId('welcome-dropzone')).toBeVisible();
  } finally {
    await peer.close();
  }

  await id('block-prose-1-0').click();
  await editor.fill('Alternate ending');
  await editor.press('Control+Enter');
  await expect(id('block-prose-1-0')).toHaveText('Alternate ending');
  await id('btn-close-book-home').click();
  await id('replace-book-save').click();
  await expect(id('toast-stack')).toContainText(/changed on disk/i);
  await expect(id('replace-book-confirm')).toBeVisible();
  const [backup] = await Promise.all([
    page.waitForEvent('download'), id('replace-book-download').click(),
  ]);
  const buffer = await readDownloadBuffer(backup);
  expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().hasUnsavedChanges)).toBe(true);
  await id('confirm-close-book').click();
  await reopenOnlyBook(page, 'Ready for binding');
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '');
  await id('input-import-file').setInputFiles({ name: 'alternate.quire', mimeType: 'application/zip', buffer });
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');
  await id('view-mode-edit').click();
  await expect(id('block-prose-1-0')).toHaveText('Alternate ending');
});
