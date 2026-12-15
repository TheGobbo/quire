import type { Page } from '@playwright/test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio, waitForDraftSaved } from './helpers';
import { expect, test } from './test';

type Gate = Window & { releaseCommands?: () => void };

/** Hold the real worker request so both sides of the loading transition are observable. */
async function holdCommands(
  page: Page,
  operation: 'chapters' | 'scan' | 'split' | 'organize' | 'partition' | 'preset' | 'combine' | 'manuscript',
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
    await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().lastError)).toBeTruthy();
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
