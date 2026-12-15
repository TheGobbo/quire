import type { Locator, Page } from '@playwright/test';
import { buildSampleEpub, buildZip, extractZipEntries } from './fixtures';
import { importEpubFromWelcome, openStudio, readDownloadBuffer, waitForDraftSaved } from './helpers';
import { expect, test } from './test';

type Gate = Window & { releaseCommands?: () => void };

/** Hold the real worker request so both sides of the loading transition are observable. */
async function holdCommands(
  page: Page,
  operation: 'chapters' | 'scan' | 'split' | 'organize' | 'partition' | 'preset' | 'combine' | 'manuscript' | 'archive',
) {
  await page.evaluate((operation) => {
    const post = Worker.prototype.postMessage;
    const queued: (() => void)[] = [];
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      const message = args[0] as {
        method?: string;
        args?: {
          inspect_structure?: { tree_limit?: number };
          organize_literary?: unknown;
          export_preset?: unknown;
          set_physical_splits?: { explicit?: { dry_run?: boolean } };
          edit_text?: { smart_typography?: { dry_run?: boolean } };
        }[];
      };
      const cmd = message?.method === 'command' ? message.args?.[0] : undefined;
      const hold = {
        chapters: (cmd?.inspect_structure?.tree_limit ?? 0) > 200,
        organize: cmd?.organize_literary,
        partition: cmd?.set_physical_splits?.explicit?.dry_run === false,
        preset: cmd?.export_preset,
        combine: message?.method === 'importManuscripts',
        manuscript: message?.method === 'exportManuscript',
        archive: message?.method === 'exportProjectArchive',
        split: cmd?.set_physical_splits?.explicit?.dry_run,
        scan: cmd?.edit_text?.smart_typography?.dry_run,
      }[operation];
      const send = () => post.apply(this, args as Parameters<Worker['postMessage']>);
      if (hold) queued.push(send);
      else send();
    };
    (window as Gate).releaseCommands = () => {
      Worker.prototype.postMessage = post;
      if (!queued.length) throw new Error('Expected a pending worker request');
      queued.forEach((send) => send());
    };
  }, operation);
  return () => page.evaluate(() => (window as Gate).releaseCommands!());
}

test.beforeEach(async ({ page }, testInfo) => {
  test.skip(testInfo.project.name !== 'browser-wasm', 'Controls worker delivery in the WASM runtime');
  await openStudio(page);
  const title = 'Folio study';
  const book = buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 1 });
  await importEpubFromWelcome(page, 'folios.epub', book, title);
});

test('Save First disables dismissal only while the archive is pending', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await waitForDraftSaved(page, 'Folio study');
  await id('view-mode-edit').click();
  await id('block-prose-1-0').click();
  await id('block-editor-1-0').fill('Unapplied change');
  await id('ribbon-tab-file').click();
  await id('ribbon-close-book').click();
  const dialog = id('replace-book-confirm');
  const close = dialog.locator('[data-q-dialog-dismiss]');
  const release = await holdCommands(page, 'archive');
  const download = page.waitForEvent('download');
  try {
    await id('save-before-close-book').click();
    await expect(close).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeVisible();
  } finally {
    await release();
  }
  await download;
  await close.click();
  await expect(dialog).toBeHidden();
  await expect(id('block-editor-1-0')).toHaveValue('Unapplied change');
});

test('slow chapter loading stays centered and a late reply respects Escape', async ({ page }) => {
  const release = await holdCommands(page, 'chapters');
  await page.getByTestId('ribbon-tab-structure').click();
  await page.getByTestId('ribbon-split-books').click();
  const dialog = page.getByTestId('split-books-dialog');
  const stage = dialog.getByTestId('split-books-loading');
  const card = stage.getByRole('status', { name: /Loading chapters/ });
  await expect(card).toBeVisible();
  const offset = await card.evaluate((el) => {
    const body = el.parentElement!.getBoundingClientRect();
    const rect = el.getBoundingClientRect();
    return Math.hypot(
      rect.x + rect.width / 2 - (body.x + body.width / 2),
      rect.y + rect.height / 2 - (body.y + body.height / 2),
    );
  });
  expect(offset).toBeLessThanOrEqual(1);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await release();
  // A subsequent worker round trip must complete without the old dialog reclaiming focus.
  await page.getByTestId('ribbon-tab-edit').click();
  await page.getByTestId('ribbon-smart-typography').click();
  await expect(page.getByTestId('edit-review-tree')).toBeVisible();
  await expect(dialog).toBeHidden();
});

test('Include all uses the current exclusions while the split preview is pending', async ({ page }) => {
  await page.getByTestId('ribbon-tab-structure').click();
  await page.getByTestId('ribbon-split-books').click();
  const dialog = page.getByTestId('split-books-dialog');
  const note = dialog.getByTestId('splits-unassigned-note');
  const apply = dialog.getByTestId('confirm-split-books');
  await dialog.getByTestId('split-toggle-2').click();
  await expect(apply).toBeEnabled();
  await expect(note).toContainText('Excluded from print (1)');

  const release = await holdCommands(page, 'split');
  try {
    await dialog.getByTestId('split-toggle-3').click();
    await expect(note).toContainText('Excluded from print (2)');
    await dialog.getByTestId('split-include-all').click();
    await expect(note).toHaveCount(0);
  } finally {
    await release();
  }
  await expect(dialog.getByTestId('splits-summary')).toContainText('240 ch');
  await expect(apply).toBeDisabled();
});

test('editing a book again while its preview is pending keeps the latest title and subtitle', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await id('ribbon-tab-structure').click();
  await id('ribbon-split-books').click();
  await id('split-here-4').click();
  const apply = id('confirm-split-books');
  const row = id('split-book-1');
  const field = (name: string) => row.getByRole('textbox', { name, exact: true });
  const title = field('Book title');
  await expect(apply).toBeEnabled();
  await id('split-rename-1').click();
  await title.fill('Revised title');
  for (const stroke of [
    { key: 'Enter', isComposing: true },
    { key: 'Escape', isComposing: true },
    { key: 'Enter', repeat: true },
  ]) {
    await title.dispatchEvent('keydown', stroke);
    await expect(title).toBeFocused();
    await expect(title).toHaveValue('Revised title');
  }
  await field('Subtitle').fill('Opening');
  const release = await holdCommands(page, 'split');
  try {
    await title.press('Enter');
    await expect(apply).toBeDisabled();
    await expect(row).toBeFocused();
    await expect(row).toContainText('Revised title');
    await expect(row).toContainText('Opening');
    await page.keyboard.press('F2');
    await expect(title).toHaveValue('Revised title');
    await expect(field('Subtitle')).toHaveValue('Opening');
    await field('Author line').fill('B. Leblanc');
  } finally {
    await release();
  }
  await apply.click();
  await expect(id('split-books-dialog')).toBeHidden();
  await id('ribbon-split-books').click();
  await id('split-rename-1').click();
  await expect(title).toHaveValue('Revised title');
  await expect(field('Subtitle')).toHaveValue('Opening');
  await expect(field('Author line')).toHaveValue('B. Leblanc');
  await title.press('Escape');
  await expect(row).toBeFocused();
});

test('a missing book title stays empty until the binder corrects it and retries the preview', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await waitForDraftSaved(page, 'Folio study');
  await id('ribbon-tab-file').click();
  const [backup] = await Promise.all([page.waitForEvent('download'), id('ribbon-export-archive').click()]);
  const entries = extractZipEntries(await readDownloadBuffer(backup));
  const manifest = entries.find((entry) => entry.name === 'project.json')!;
  const project = JSON.parse(manifest.data.toString());
  project.work.metadata.title = '';
  project.volumes[0].title = '';
  manifest.data = Buffer.from(JSON.stringify(project));
  await id('ribbon-close-book').click();
  await id('input-import-file').setInputFiles({ name: 'missing.quire', mimeType: 'application/zip', buffer: buildZip(entries) });
  await id('ribbon-tab-structure').click();
  await id('ribbon-split-books').click();
  await expect(id('splits-preview-error')).toBeVisible();
  await id('split-rename-1').click();
  const title = id('split-book-1').getByRole('textbox', { name: 'Book title' });
  await expect(title).toHaveValue('');
  const apply = id('confirm-split-books');
  await expect(apply).toBeDisabled();
  await title.fill('Restored title');
  await apply.click();
  await expect(apply).toHaveText('Apply');
  await apply.click();
  await expect(id('split-books-dialog')).toBeHidden();
  await id('ribbon-split-books').click();
  await expect(id('split-book-1')).toContainText('Restored title');
});

test('merging by handle keeps an open rename with its original book', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await id('ribbon-tab-structure').click();
  await id('ribbon-split-books').click();
  for (const chapter of [3, 5, 7]) await id(`split-here-${chapter}`).click();
  const rename = async (book: number, name: string) => {
    await id(`split-rename-${book}`).click();
    await id(`split-book-${book}`).getByRole('textbox', { name: 'Book title' }).fill(name);
  };
  const merge = async (key: string) => {
    await id('split-handle-2').press(key);
    await expect(id('split-book-1')).toBeFocused();
  };
  await rename(4, 'Final folio');
  await merge('Delete');
  await expect(id('split-book-3')).toContainText('Final folio');
  // The earlier book keeps its name. The removed book cannot rename the following one.
  await rename(2, 'Removed folio');
  await merge('Backspace');
  await expect(id('split-book-1')).toContainText('Folio study');
  await expect(id('split-book-2')).toContainText('Final folio');
  await id('confirm-split-books').click();
  await expect(id('split-books-dialog')).toBeHidden();
  await id('ribbon-split-books').click();
  await expect(id('split-book-2')).toContainText('Final folio');
});

async function expectDraftLocked(dialog: Locator) {
  const fields = dialog.locator(
    'input:not([type="hidden"]), textarea, select, [contenteditable]:not([contenteditable="false"])',
  );
  for (const field of await fields.all()) await expect(field).not.toBeEditable();
  for (const slider of await dialog.getByRole('slider').all()) await expect(slider).toBeDisabled();
}

for (const [action, dialogId, fieldId, submitId] of [
  ['preset', 'preset-dialog', 'preset-export-name', 'preset-export-submit'],
  ['combine', 'combine-import-dialog', 'combine-title-input', 'combine-submit'],
  ['partition', 'split-books-dialog', 'split-subtitle-pattern', 'confirm-split-books'],
] as const) {
  test(`${action} keeps the draft guarded until the write completes`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const canUnload = () => page.evaluate(() =>
      window.dispatchEvent(new Event('beforeunload', { cancelable: true })),
    );
    await waitForDraftSaved(page, 'Folio study');
    await expect.poll(canUnload).toBe(true);
    if (action === 'combine') {
      await id('input-import-file').setInputFiles(['First', 'Last'].map((name) => ({
        name: `${name}.md`, mimeType: 'text/markdown', buffer: Buffer.from(`# ${name}\n\nProof.\n`),
      })));
    } else if (action === 'preset') {
      await id('ribbon-tab-file').click();
      await id('ribbon-style-presets').click();
    } else {
      await id('ribbon-tab-structure').click();
      await id('ribbon-split-books').click();
      await id('split-toggle-2').click();
      await id('split-here-4').click();
      await expect(id('split-handle-2')).toBeEnabled();
    }
    const dialog = id(dialogId);
    const field = id(fieldId);
    await field.fill('Folio {n}');
    await field.press('Tab');
    const chooser = action === 'combine'
      ? (await Promise.all([page.waitForEvent('filechooser'), id('combine-add-files').click()]))[0]
      : null;
    const release = await holdCommands(page, action);
    try {
      await id(submitId).click();
      await expect(field).not.toBeEditable();
      if (action === 'partition') {
        const row = id('split-book-1');
        await expect(id('split-rename-1')).toBeDisabled();
        await row.getByText('Folio study', { exact: true }).dblclick();
        for (const key of ['F2', 'Enter']) {
          await row.press(key);
          await expect(row.getByRole('textbox')).toHaveCount(0);
        }
        await expect(id('split-segment-1')).toHaveCSS('cursor', 'not-allowed');
        await expect(id('split-handle-2')).toBeDisabled();
      }
      await expectDraftLocked(dialog);
      if (chooser) {
        await chooser.setFiles({ name: 'Late.md', mimeType: 'text/markdown', buffer: Buffer.from('# Late') });
        await expect(dialog).not.toContainText('Late.md');
      }
      await expect(dialog.locator('[data-q-dialog-dismiss]')).toBeDisabled();
      await page.keyboard.press('Escape');
      await expect(id('dialog-dirty-guard')).toBeHidden();
      await expect(dialog).toHaveAttribute('data-q-dirty', 'true');
      expect(await canUnload()).toBe(false);
    } finally {
      await release();
    }
    await expect(dialog).toBeHidden();
  });
}

for (const action of ['rename-node', 'group-nodes']) {
  test(`${action} accepts no further edits or dismissals during a save`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await id('tree-node-2').click();
    await id('ribbon-tab-structure').click();
    await id(`ribbon-${action}`).click();
    const dialog = id(`${action}-dialog`);
    const title = dialog.getByRole('textbox', { name: 'Section title' });
    const tooLong = 'Spring '.repeat(120);
    await title.fill(tooLong);
    await title.press('Enter');
    await expect.poll(() => page.evaluate(() => {
      const { __quireAgent } = window as unknown as { __quireAgent: { getCraftTelemetry(): { lastError: string | null } } };
      return __quireAgent.getCraftTelemetry().lastError;
    })).toBeTruthy();
    await expect(title).toHaveValue(tooLong);
    await expect(title).toBeFocused();
    await title.fill('Early spring');
    await title.dispatchEvent('keydown', { key: 'Enter', isComposing: true });
    await title.press('Escape');
    await expect(id('dialog-dirty-guard')).toBeVisible();
    const release = await holdCommands(page, 'organize');
    try {
      await title.press('Enter');
      await expect(title).not.toBeEditable();
      await expectDraftLocked(dialog);
      await expect(title).toBeFocused();
      await page.keyboard.type('!');
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('combobox').first()).toBeDisabled();
      await expect(dialog.getByRole('checkbox').first()).toBeDisabled();
      await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled();
      await expect(dialog.locator('[data-q-dialog-dismiss]')).toBeDisabled();
      await page.keyboard.press('Escape');
      await expect(id('dialog-dirty-guard')).toBeHidden();
      await expect(title).toHaveValue('Early spring');
      expect(await page.evaluate(() =>
        window.dispatchEvent(new Event('beforeunload', { cancelable: true })),
      )).toBe(false);
    } finally {
      await release();
    }
    await expect(dialog).toBeHidden();
    await expect(id('literary-tree')).toContainText('Early spring');
    await id('btn-undo').click();
    await expect(id('literary-tree')).not.toContainText('Early spring');
  });
}

test('manuscript export keeps both exits locked until the report arrives', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await id('ribbon-tab-file').click();
  await id('ribbon-export-manuscript').click();
  const dialog = id('export-manuscript-dialog');
  const dismiss = dialog.locator('[data-q-dialog-dismiss]');
  await id('export-format-markdown').click();
  await id('export-opt-bundle-images').click();
  const release = await holdCommands(page, 'manuscript');
  try {
    await id('export-manuscript-submit').click();
    await expect(id('export-manuscript-close')).toBeDisabled();
    await expectDraftLocked(dialog);
    await expect(dismiss).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeVisible();
  } finally {
    await release();
  }
  await expect(id('export-manuscript-report')).toBeVisible();
  await expect(id('export-manuscript-close')).toBeEnabled();
  await dismiss.click();
  await expect(dialog).toBeHidden();
});

test('initial scan has one status and a rescan never blanks the refresh button', async ({ page }) => {
  const release = await holdCommands(page, 'scan');
  await page.getByTestId('ribbon-tab-edit').click();
  await page.getByTestId('ribbon-smart-typography').click();
  const panel = page.getByTestId('smart-typography-dialog');
  const refresh = panel.getByTestId('btn-smart-dry-run');
  await expect(panel.getByRole('status', { name: 'Loading…' })).toBeVisible();
  await expect(panel.getByText('Loading…', { exact: true })).toHaveCount(1);
  await expect(refresh.locator('svg')).toBeVisible();
  await release();
  await expect(panel.getByTestId('edit-review-tree')).toBeVisible();

  const finish = await holdCommands(page, 'scan');
  await refresh.evaluate((button) => {
    const observer = new MutationObserver(() => {
      if (!button.querySelector('svg, [data-q-slot="pending-spinner"]')) {
        button.dataset.blanked = 'true';
      }
    });
    observer.observe(button, { childList: true, subtree: true });
  });
  await refresh.click();
  await expect(refresh.locator('[data-q-slot="pending-spinner"]')).toBeVisible();
  await expect(panel.getByTestId('edit-review-tree')).toBeVisible();
  await finish();
  await expect(refresh.locator('svg')).toBeVisible();
  await expect(refresh).not.toHaveAttribute('data-blanked', 'true');
});
