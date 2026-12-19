import { buildSampleEpub, buildSamplePdf, buildSamplePng, buildZip } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, importPdfFromWelcome, openAssetsFromPalette, openStudio, readDownloadBuffer } from './helpers';
import { expect, type Page, test } from './test';

// With the clock installed, Firefox can miss a later chooser if the last listener
// is removed between clicks. Keep one counter while each click waits for its own event.
function watchFileChoosers(page: Page) {
  let count = 0;
  const record = () => { count++; };
  page.on('filechooser', record);
  return (expected: number) => {
    page.off('filechooser', record);
    expect(count).toBe(expected);
  };
}

async function failFontUpload(page: Page) {
  const pick = page.waitForEvent('filechooser');
  await page.getByTestId('assets-upload-font').click();
  await (await pick).setFiles({ name: 'broken.ttf', mimeType: 'font/ttf', buffer: Buffer.from('broken') });
  await expect(page.getByTestId('toast-stack').getByRole('alert')).toBeVisible();
}

for (const viewport of [{ width: 1366, height: 768 }, { width: 390, height: 844 }]) {
  test(`dialog notices join the Tab cycle and restore the previous control at ${viewport.width}px`, async ({ page }) => {
    await openStudio(page, viewport);
    await openAssetsFromPalette(page);
    const dialog = page.getByTestId('assets-dialog');
    const first = dialog.getByRole('button', { name: 'Dismiss dialog' });
    const last = dialog.getByRole('button', { name: 'Close', exact: true });
    const error = page.getByTestId('toast-danger');
    const details = page.getByTestId('toast-action-danger');
    const dismiss = error.getByRole('button', { name: 'Dismiss notification' });
    await expect(page.getByTestId('assets-upload-font')).toBeEnabled();
    await page.clock.install();
    const checkChoosers = watchFileChoosers(page);
    await failFontUpload(page);

    // Neither the upload nor the notification takes focus from the user.
    await expect(page.getByTestId('assets-upload-font')).toBeFocused();
    await last.press('Tab');
    await expect(error).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(details).toBeFocused();
    await page.clock.fastForward(8_000);
    await expect(details).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('settings-diagnostics')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('settings-dialog')).toBeHidden();
    await expect(last).toBeFocused();

    // A retry creates a fresh alert. Its last button wraps back to the same dialog.
    await failFontUpload(page);
    await first.press('Shift+Tab');
    await expect(dismiss).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(first).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Space');
    await expect(error).toBeHidden();
    await expect(first).toBeFocused();
    await expect(dialog).toBeVisible();

    // Escape on a notice action belongs to the dialog, and never traps a later dialog.
    await failFontUpload(page);
    checkChoosers(3);
    await last.press('Tab');
    await page.keyboard.press('Tab');
    await expect(details).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(error).toBeVisible();
    await page.clock.fastForward(8_000);
    await expect(error).toBeHidden();
    await openAssetsFromPalette(page);
    await last.press('Tab');
    await expect(first).toBeFocused();
  });
}

test.describe('compact notifications', () => {
  test.use({ hasTouch: true, reducedMotion: 'reduce' });

  async function resize(page: Page, viewport: { width: number; height: number }) {
    // Let the real resize event schedule placement before advancing its animation frame.
    const resized = page.evaluate(() => new Promise<void>((resolve) => {
      window.addEventListener('resize', () => resolve(), { once: true });
    }));
    await page.setViewportSize(viewport);
    await resized;
  }

  async function expectFreeFooter(page: Page) {
    await page.clock.runFor(64);
    const stack = page.getByTestId('toast-stack');
    const footer = page.locator('[data-q-dialog-footer]:visible');
    const row = (await footer.boundingBox())!;
    const first = (await footer.getByRole('button').first().boundingBox())!;
    const box = (await stack.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(row.x);
    expect(box.x + box.width).toBeLessThan(first.x);
    expect(box.y).toBeGreaterThanOrEqual(row.y);
    expect(box.y + box.height).toBeLessThanOrEqual(row.y + row.height);
    for (const button of await stack.getByRole('button').all()) await button.tap({ trial: true });
  }

  test('fresh upload errors leave the next chooser reachable and the full remedy available', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
    await openStudio(page, { width: 390, height: 844 });
    await page.keyboard.press('Control+k');
    await id('palette-item-assets').tap();
    await expect(id('assets-upload-font')).toBeEnabled();
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    const checkChoosers = watchFileChoosers(page);
    const errors = id('toast-stack').getByRole('alert');
    const names = ['empty.zip', 'A collection of fonts for the second illustrated edition.zip'];
    for (const name of names) {
      await id('assets-font-file').setInputFiles({ name, mimeType: 'application/zip', buffer: buildZip([]) });
      await expect(errors).toContainText(name);
      await expectFreeFooter(page);
      const [pick] = await Promise.all([page.waitForEvent('filechooser'), id('assets-bulk-upload-initials').tap()]);
      await pick.setFiles([]);
      await expect(errors).toBeVisible();
    }
    checkChoosers(names.length);
    // Wider dialogs expose both reports. Each keeps its own filename, remedy and timer.
    await resize(page, { width: 760, height: 700 });
    await expect(errors).toHaveCount(2);
    for (const [index, name] of names.entries()) {
      if (index) await resize(page, { width: 390, height: 844 });
      await expectFreeFooter(page);
      await page.locator('[data-q-dialog-footer] button').last().press('Tab');
      const first = errors.first();
      await expect(first).toBeFocused();
      expect((await first.ariaSnapshot()).split(name)).toHaveLength(2);
      const full = id('hover-tooltip');
      await expect(full).toContainText(name);
      const remedy = await full.innerText();
      await page.keyboard.press('Tab');
      await expect(first.getByTestId('toast-action-danger')).toBeFocused();
      await page.clock.fastForward(8_000);
      await page.keyboard.press('Enter');
      await expect(id('settings-diagnostics')).toContainText(remedy);
      await page.keyboard.press('Escape');
      await page.clock.runFor(64);
      await expect(id('settings-dialog')).toBeHidden();
      await expect(errors).toHaveCount(names.length - index - 1);
    }
    await page.clock.resume();
  });

  test('fresh shelf saves leave the book list reachable at narrow phone widths', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 390, height: 844 });
    const title = 'Volume two of the collected letters and sketches from the binding workshop';
    for (const book of ['Volume one', title]) {
      await importEpubFromWelcome(page, book + '.epub', buildSampleEpub({ title: book }), book);
      await dismissVisibleNotices(page);
      await id('ribbon-tab-file').tap();
      await id('ribbon-open-bookshelf').tap();
      await expect(id('bookshelf-save-btn')).toBeEnabled();
      if (book === title) {
        await page.clock.install();
        await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
      }
      await id('bookshelf-save-btn').tap();
      await expect(id('toast-ok')).toContainText(book);
      if (book !== title) {
        await page.keyboard.press('Escape');
        await expect(id('bookshelf-dialog')).toBeHidden();
        await id('btn-close-book-home').tap();
        await expect(id('welcome-dropzone')).toBeVisible();
      }
    }
    await expectFreeFooter(page);
    await resize(page, { width: 320, height: 640 });
    await expectFreeFooter(page);
    await page.locator('[data-q-dialog-footer] button').last().press('Tab');
    await expect(id('hover-tooltip')).toContainText(title);
    const sibling = page.locator('[data-testid^="bookshelf-entry-"]').filter({ hasText: 'Volume one' });
    const [copy] = await Promise.all([
      page.waitForEvent('download'),
      sibling.locator('[data-testid^="bookshelf-download-"]').tap(),
    ]);
    expect(copy.suggestedFilename()).toContain('volume-one');
    await page.clock.resume();
  });

  test('a covered field keeps its alert actionable across visits to a nested sheet', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'chapters.epub', buildSampleEpub());
    await id('ribbon-tab-design').tap();
    await id('ribbon-book-pages').tap();
    const title = id('page-design-title-input');
    const error = id('toast-danger');
    await title.fill('A'.repeat(512));
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await id('book-pages-close').tap();
    await expect(title).toHaveAttribute('aria-invalid', 'true');
    await expect(error).toHaveCount(0);

    // A fresh refusal while the field is inert needs its own actionable notice.
    const sheet = id('book-pages-add-popover');
    await id('book-pages-add-btn').tap();
    await id('book-pages-add-kind-dedication').tap();
    await id('book-pages-add-confirm').tap();
    await expect(error).toBeVisible();
    const message = await error.locator('span').first().innerText();
    await sheet.getByRole('button', { name: 'Cancel' }).tap();
    await expect(sheet).toBeHidden();
    await page.clock.runFor(64);
    await expect(error).toBeHidden();
    await title.fill('Chapters');
    await title.press('Tab');
    for (const add of [false, true]) {
      await id('book-pages-add-btn').tap();
      await id('book-pages-add-kind-dedication').tap();
      await page.clock.runFor(64);
      const box = (await sheet.boundingBox())!;
      const card = (await error.boundingBox())!;
      expect(card.y + card.height).toBeLessThanOrEqual(box.y);
      const action = add ? id('book-pages-add-confirm') : sheet.getByRole('button', { name: 'Cancel' });
      await action.tap();
      await expect(sheet).toBeHidden();
      await page.clock.runFor(64);
      await expect(error).toHaveCount(1);
      await expect(error).toBeHidden();
      await expect(id('page-design-added-name')).toBeVisible({ visible: add });
    }
    await id('book-pages-add-btn').tap();
    await page.clock.runFor(64);
    await expect(error).toBeVisible();
    await id('toast-action-danger').tap();
    await expect(id('settings-diagnostics')).toContainText(message);
    await page.clock.resume();
  });

  test('an earlier error leaves the next dialog usable and returns where it fits', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const small = { width: 390, height: 700 };
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
    await openStudio(page, small);
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await id('input-import-file').setInputFiles({
      name: 'broken.epub', mimeType: 'application/epub+zip', buffer: Buffer.from('invalid'),
    });
    const error = id('toast-danger');
    await expect(error).toBeVisible();
    const message = await error.locator('span').first().innerText();
    await openAssetsFromPalette(page);
    const bulk = id('assets-bulk-upload-initials');
    await expect(bulk).toBeEnabled();
    await page.clock.runFor(64);
    await expect(error).toBeHidden();
    const checkChoosers = watchFileChoosers(page);
    const [pick] = await Promise.all([page.waitForEvent('filechooser'), bulk.tap()]);
    await pick.setFiles([]);
    await expect(error).toBeHidden();
    // A fresh alert still belongs to this dialog. Tapping its dismissal must not revive
    // the covered card under the stationary pointer.
    await failFontUpload(page);
    checkChoosers(2);
    await expect(error).toHaveCount(2);
    const fresh = id('toast-stack').getByRole('alert');
    await expect(fresh).not.toContainText(message);
    await fresh.getByRole('button').last().tap();
    await expect(error).toHaveCount(1);
    await expect(error).toBeHidden();
    await expect(id('assets-upload-font')).toBeFocused();
    const visibility = () => expect.poll(async () => {
      await page.clock.runFor(32);
      return error.isVisible();
    });
    await page.setViewportSize({ width: 1366, height: 768 });
    await visibility().toBe(true);
    await expect(error).toContainText(message);
    await page.setViewportSize(small);
    await visibility().toBe(false);
    await page.keyboard.press('Escape');
    await page.clock.runFor(64);
    await expect(id('assets-dialog')).toBeHidden();
    await expect(error).toBeVisible();
    await expect(error).toContainText(message);
    await id('toast-action-danger').tap();
    await expect(id('settings-diagnostics')).toBeVisible();
    await expect(error).toBeHidden();
    await page.clock.resume();
  });
});

test('concurrent notices share free footer space and follow a nested confirmation', async ({ page }) => {
  await openStudio(page, { width: 1366, height: 768 });
  await openAssetsFromPalette(page);
  const dialog = page.getByTestId('assets-dialog');
  const upload = page.getByTestId('assets-upload-craft');
  const stack = page.getByTestId('toast-stack');
  const image = { name: 'star.png', mimeType: 'image/png', buffer: buildSamplePng(24, 24) };
  const choose = async () => {
    await page.getByTestId('assets-craft-id').fill('Star');
    const pick = page.waitForEvent('filechooser');
    await upload.click();
    await (await pick).setFiles(image);
  };
  await expect(upload).toBeEnabled();
  // Hold both lifetimes while checking the whole row, including on a busy worker.
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  const checkChoosers = watchFileChoosers(page);
  await choose();
  await expect(page.getByTestId('toast-ok')).toBeVisible();
  const before = await dialog.boundingBox();
  await failFontUpload(page);
  const cards = stack.locator(':scope > [data-q-persistent-overlay]:visible');
  await expect(cards).toHaveCount(2);
  await stack.hover();
  expect(await stack.getAttribute('data-q-toast-lane')).toBe('');
  await stack.evaluate((el) => Promise.all(el.getAnimations({ subtree: true }).map((a) => a.finished)));
  const footer = (await dialog.locator('[data-q-dialog-footer]').boundingBox())!;
  const close = (await dialog.getByRole('button', { name: 'Close', exact: true }).boundingBox())!;
  let left = footer.x;
  for (const card of await cards.all()) {
    const box = (await card.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(left);
    left = box.x + box.width;
    expect(left).toBeLessThanOrEqual(close.x);
    expect(box.y).toBeGreaterThanOrEqual(footer.y);
    expect(box.y + box.height).toBeLessThanOrEqual(footer.y + footer.height);
    for (const button of await card.getByRole('button').all()) await button.click({ trial: true });
  }
  expect(await dialog.boundingBox()).toEqual(before);
  await page.getByTestId('assets-bulk-upload-initials').click({ trial: true });

  await choose();
  checkChoosers(3);
  const confirm = page.getByTestId('assets-overwrite-confirm');
  await expect(confirm).toBeVisible();
  await page.clock.runFor(32);
  await page.getByTestId('confirm-assets-overwrite').press('Tab');
  await expect(page.getByTestId('toast-ok')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('toast-ok').getByRole('button', { name: 'Dismiss notification' })).toBeFocused();
  await page.keyboard.press('Escape');
  await page.clock.runFor(32);
  await expect(confirm).toBeHidden();
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Close', exact: true }).press('Tab');
  await expect(page.getByTestId('toast-ok')).toBeFocused();
  await page.clock.resume();
});

test('concurrent print notices leave the next sample reachable as the available space changes', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const title = 'The bookbinder and the collector, second edition';
  await openStudio(page, { width: 1366, height: 768 });
  await importPdfFromWelcome(page, 'proof.pdf', buildSamplePdf({ title, damagedContentPages: [1] }), title);
  await expect(id('imposed-sheet-stage')).toBeVisible();
  await dismissVisibleNotices(page);
  await id('view-mode-spread').click();
  await id('btn-open-test-print').click();
  const dialog = id('test-print-dialog');
  const stack = id('toast-stack');
  const sheet = id('btn-test-print-sheet');
  await expect(sheet).toBeEnabled();
  // Keep both receipts active so an intercepted click cannot pass after they time out.
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  const sample = async (kind: 'single' | 'sheet') => {
    const [file] = await Promise.all([
      page.waitForEvent('download'),
      id(`btn-test-print-${kind}`).click(),
    ]);
    await expect(id('test-print-warnings')).toContainText(file.suggestedFilename());
    return readDownloadBuffer(file);
  };
  await sample('single');
  const expected = await sample('sheet');
  for (const viewport of [{ width: 1366, height: 768 }, { width: 760, height: 700 }, { width: 1024, height: 530 }]) {
    await page.setViewportSize(viewport);
    await page.clock.runFor(64);
    await expect(stack.locator(':scope > :visible')).toHaveCount(2);
    const surface = (await dialog.boundingBox())!;
    const notices = (await stack.boundingBox())!;
    expect(notices.y >= surface.y + surface.height || notices.x >= surface.x + surface.width).toBe(true);
    await expect(sheet).toBeInViewport({ ratio: 1 });
    expect(await sample('sheet')).toEqual(expected);
    await expect(stack.locator(':scope > :visible')).toHaveCount(2);
    expect(await dialog.boundingBox()).toEqual(surface);
  }
  await stack.getByRole('button', { name: 'Dismiss notification' }).last().click();
  await expect(id('toast-warn')).toHaveCount(1);
  await expect(dialog).toBeVisible();
  await page.clock.resume();
});
