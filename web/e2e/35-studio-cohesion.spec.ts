import { expect, test, type Page } from './test';
import { buildSampleEpub, buildSamplePdf } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, importPdfFromWelcome, openStudio, openTab } from './helpers';

const title = 'The Bindery Chronicles';
const book = buildSampleEpub({ title, chapters: 4, paragraphsPerChapter: 4 });

async function openBook(page: Page, width: number, height: number) {
  await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
  await openStudio(page, { width, height });
  await importEpubFromWelcome(page, 'chapters.epub', book, title);
  await dismissVisibleNotices(page);
  await page.evaluate(() => document.fonts.ready);
}

/** The pane splitters: a ribbon's group separators are drawn rules, not handles. */
const splitters = (page: Page) => page.locator('[role="separator"]:not([data-q-slot="ribbon-separator"]):visible');

async function openReview(page: Page) {
  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-smart-typography').click();
  await expect(page.getByTestId('edit-review-tree')).toBeVisible();
}

test('narrowing the sidebar preserves readable rule names, checkboxes and separate examples', async ({ page }) => {
  await openBook(page, 1366, 768);
  const grip = (await splitters(page).first().boundingBox())!;
  const y = grip.y + grip.height / 2;
  await page.mouse.move(grip.x + grip.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(grip.x - 130, y, { steps: 8 });
  await page.mouse.up();
  await expect.poll(async () => (await page.getByTestId('left-pane').boundingBox())!.width).toBeLessThan(170);
  await openReview(page);
  await expect(page.getByTestId('left-pane').getByTestId('edit-rules-pane')).toHaveCount(0);
  await page.getByTestId('btn-edit-open-rules').click();
  const names = page.locator('[data-testid^="smart-rule-filter-"]');
  const rows = await names.evaluateAll((labels) => labels.map((label) => {
    const name = label.getBoundingClientRect();
    const check = label.previousElementSibling!.getBoundingClientRect();
    const example = label.parentElement!.nextElementSibling!.getBoundingClientRect();
    return {
      id: label.dataset.testid,
      gap: name.left - check.right,
      lines: name.height / parseFloat(getComputedStyle(label).lineHeight),
      separate: name.right <= example.left || name.bottom <= example.top,
    };
  }));
  expect(rows.length).toBeGreaterThan(1);
  for (const row of rows) {
    expect(row.gap, row.id).toBeGreaterThan(2);
    expect(row.lines, row.id).toBeLessThanOrEqual(3);
    expect(row.separate, row.id).toBe(true);
  }
});

test('review columns stay aligned and a pinned chapter leaves every focused change visible', async ({ page }) => {
  await openBook(page, 1366, 768);
  await openReview(page);
  const tree = page.getByTestId('edit-review-tree');
  const checks = tree.locator('[data-testid^="edit-occ-check-"]');
  await expect(checks.nth(6)).toBeVisible();
  await page.getByTestId('btn-edit-open-rules').click();
  for (const region of [page.getByTestId('edit-rules-pane'), tree]) {
    const columns = await region.getByText('→', { exact: true }).evaluateAll((arrows) =>
      arrows.map((arrow) => arrow.getBoundingClientRect().left),
    );
    expect(columns.length).toBeGreaterThan(1);
    expect(Math.max(...columns) - Math.min(...columns)).toBeLessThanOrEqual(1);
  }

  const check = checks.nth(4);
  const top = (await tree.boundingBox())!.y;
  await check.focus();
  await page.keyboard.press('Tab');
  await check.evaluate((el) => {
    const list = el.closest('[role="tree"]')!;
    list.scrollTop += el.getBoundingClientRect().top - list.getBoundingClientRect().top - 8;
  });
  await expect.poll(async () => (await tree.boundingBox())!.y).toBeGreaterThan(top);
  await page.keyboard.press('Shift+Tab');
  await expect(check).toBeFocused();
  await expect.poll(() => check.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
    return hit !== null && el.contains(hit);
  })).toBe(true);
});

test('long replacements fit each review row and keep the full change in its tip', async ({ page }) => {
  await openBook(page, 1024, 768);
  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-find-replace').click();
  const replacement = 'an artisan with a remarkable talent for binding and repairing books';
  await page.getByTestId('input-find-text').fill('craftsperson');
  await page.getByTestId('input-replace-text').fill(replacement);
  const change = page.getByTestId('edit-review-tree').locator('button').filter({ hasText: replacement }).first();
  await expect(change).toHaveAttribute('data-q-tip', new RegExp(replacement));
  for (const width of [1024, 760]) {
    await page.setViewportSize({ width, height: 768 });
    await expect.poll(() => change.evaluate((button) => {
      const box = button.getBoundingClientRect();
      return [...button.querySelectorAll('ins,del')].map((part) => {
        const rect = part.getBoundingClientRect();
        return rect.y >= box.y && rect.bottom <= box.bottom && rect.width > 0;
      });
    })).toEqual([true, true]);
  }
});

test('compact proofing shares one set of rules across hits and preview', async ({ page }) => {
  await openBook(page, 700, 700);
  await openReview(page);
  const id = (key: string) => page.getByTestId(key);
  const panel = id('smart-typography-dialog');
  for (const [width, height] of [[700, 700], [667, 375]]) {
    await page.setViewportSize({ width, height });
    await expect(panel).toHaveAttribute('role', 'dialog');
    await expect(panel.getByRole('separator')).toHaveCount(0);
    await expect(id('edit-review-tree')).toBeInViewport();
    await id('btn-edit-open-rules').click();
    await expect(panel.getByTestId('edit-rules-pane')).toHaveCount(1);
    await id('btn-edit-open-rules').click();
    await id('proofing-preview').click();
    await expect(id('proofing-paper')).toBeInViewport();
    await expect(id('btn-smart-apply')).toBeInViewport({ ratio: 0.99 });
    await id('proofing-hits').click();
  }
  await page.keyboard.press('Control+f');
  const query = id('input-find-text');
  await query.fill('stitch');
  await id('input-replace-text').fill('seam');
  await id('btn-edit-open-rules').click();
  await page.keyboard.press('Control+f');
  await expect(query).toBeFocused();
  await expect(query).toHaveValue('stitch');
});

test.describe('touch studio', () => {
  test.use({ hasTouch: true });

  test('drafts, warnings and the inspector fit together without covering the compile state', async ({ page }) => {
    await openBook(page, 390, 844);
    await page.getByTestId('view-mode-edit').click();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const editor = page.locator('[data-testid^="block-editor-"]').first();
    await editor.fill((await editor.inputValue()) + ' X');
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('status-text-drafts')).toBeVisible();
    await expect(page.getByTestId('status-warnings')).toBeVisible();
    for (const width of [390, 320]) {
      await page.setViewportSize({ width, height: 844 });
      const bar = page.getByTestId('status-bar');
      await expect.poll(() => bar.evaluate((el) => {
        const bounds = el.getBoundingClientRect();
        const state = el.querySelector('[data-testid="status-compile-badge"]')!.getBoundingClientRect();
        const visible = el.querySelector('[data-testid="status-telemetry"]')!.getBoundingClientRect();
        const controls = [...el.querySelectorAll('button:enabled')].filter((b) => b.getClientRects().length);
        return state.right <= visible.right && controls.every((button) => {
          const r = button.getBoundingClientRect();
          return r.height >= 36 && r.right <= bounds.right && r.left >= bounds.left &&
            r.top >= bounds.top && r.bottom <= bounds.bottom;
        });
      })).toBe(true);
    }
  });

  test('landscape keeps proofing actions reachable while the rules scroll', async ({ page }) => {
    await openBook(page, 844, 390);
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-find-replace').click();
    await page.getByTestId('input-find-text').fill('stitch');
    await page.getByTestId('input-replace-text').fill('seam');
    const replace = page.getByTestId('btn-replace-apply');
    await expect(replace).toBeEnabled();
    for (const [width, height] of [[844, 390], [667, 375], [568, 320]]) {
      await page.setViewportSize({ width, height });
      await expect(page.getByTestId('find-replace-dialog'), String(width)).toBeInViewport({ ratio: 0.99 });
      await replace.click({ trial: true });
      await page.getByTestId('input-find-text').click({ trial: true });
      await page.getByTestId('input-replace-text').click({ trial: true });
    }
    await page.getByTestId('btn-edit-review-close').click();
    await expect(page.getByTestId('ribbon-find-replace')).toBeFocused();
  });

  test('short review keeps hits and apply visible and releases the ribbon on close', async ({ page }) => {
    await openBook(page, 540, 375);
    await openReview(page);
    for (const [width, height] of [[540, 375], [568, 320], [480, 320]]) {
      await page.setViewportSize({ width, height });
      await expect(page.getByTestId('edit-review-tree')).toBeInViewport();
      await expect(page.getByTestId('btn-smart-apply')).toBeInViewport({ ratio: 0.99 });
    }
    await page.getByTestId('btn-edit-review-close').click();
    await expect(page.getByTestId('text-edit-scroll')).toBeInViewport();
    await page.getByTestId('ribbon-collapse').click();
    const edit = page.getByTestId('ribbon-tab-manuscript');
    const collapse = page.getByTestId('ribbon-collapse');
    for (const [width, height] of [[540, 375], [667, 375]]) {
      await page.setViewportSize({ width, height });
      await expect(edit).toHaveAttribute('aria-expanded', 'false');
      await expect(edit.locator('svg:visible')).toHaveCount(1);
      await edit.tap();
      await expect(edit).toHaveAttribute('aria-expanded', 'true');
      await expect(page.getByTestId('ribbon-smart-typography')).toBeInViewport();
      await collapse.tap();
      await edit.press('Enter');
      await expect(edit).toHaveAttribute('aria-expanded', 'true');
      await collapse.tap();
    }
    await page.getByTestId('ribbon-tab-file').tap();
    await expect(page.getByTestId('ribbon-open-file')).toBeInViewport();
  });

  test('reveals a whole line even when the center of a hit is already visible', async ({ page }) => {
    await openStudio(page, { width: 680, height: 415 });
    const id = (name: string) => page.getByTestId(name);
    const title = 'Crossing '.repeat(25) + 'Azores';
    const wrapped = 'Winds and waves '.repeat(10) + 'at the lighthouse';
    const text = 'Along the quay. '.repeat(80) + 'São **Tomé**.' + ' Waves and sails.'.repeat(80) + wrapped;
    await id('input-import-file').setInputFiles({
      name: 'quay.md', mimeType: 'text/markdown', buffer: Buffer.from(`# ${title}\n\n> ${text}`),
    });
    await id('view-mode-edit').tap();
    const stage = id('text-edit-scroll');
    await stage.waitFor();
    await dismissVisibleNotices(page);
    await page.keyboard.press('Control+f');
    const find = id('ribbon-find');
    const mark = stage.locator('mark[aria-current=true]').first();
    await find.fill('São Tomé');
    await expect(id('ribbon-find-next')).toBeEnabled();
    await expect(mark).toBeInViewport({ ratio: 1 });

    // Leave the line's center in view but move its lower edge past the clipping ancestor.
    await mark.evaluate((el) => {
      const pane = el.closest('[data-testid="text-edit-scroll"]')!;
      const shell = el.closest('[data-testid="text-edit-view"]')!;
      const bottom = Math.min(pane.getBoundingClientRect().bottom, shell.getBoundingClientRect().bottom);
      const line = el.getBoundingClientRect();
      pane.scrollBy({ top: line.bottom - bottom - line.height / 4, behavior: 'instant' });
    });
    await expect(mark).toBeInViewport({ ratio: 0.5 });
    await expect(mark).not.toBeInViewport({ ratio: 1 });
    await find.press('Enter');
    await expect(mark).toBeInViewport({ ratio: 1 });
    await expect(find).toBeFocused();

    // A single mark can be taller than the entire editor. Its opening line must still be readable.
    await find.fill(wrapped);
    await expect(mark).toHaveText(wrapped);
    await expect(id('ribbon-find-next')).toBeEnabled();
    await expect.poll(() => mark.evaluate((el) => {
      const [line] = el.getClientRects();
      const x = line.left + line.width / 2;
      return [line.top + 1, line.bottom - 1].every((y) => el.contains(document.elementFromPoint(x, y)));
    })).toBe(true);
  });

  test('the disclosure fits every workflow tab without moving its neighbours', async ({ page }) => {
    await openBook(page, 540, 375);
    const tabs = page.getByTestId('top-bar').getByRole('tablist');
    const positions = () => tabs.getByRole('tab').evaluateAll((items) =>
      items.map((item) => Math.round(item.getBoundingClientRect().left)),
    );
    for (const width of [320, 540, 667]) {
      await page.setViewportSize({ width, height: 375 });
      for (const tab of await tabs.getByRole('tab').all()) {
        await tab.tap();
        await expect(tab).toHaveAttribute('aria-expanded', 'true');
        const expanded = await positions();
        await page.getByTestId('ribbon-collapse').tap();
        await expect(tab).toHaveAttribute('aria-expanded', 'false');
        await expect.poll(positions).toEqual(expanded);
        expect(await tabs.evaluate((row) => row.scrollWidth <= row.clientWidth)).toBe(true);
      }
    }
  });

  test('Find and Replace fields align across phone sizes and all its compact tools share one touch height', async ({ page }) => {
    await openBook(page, 390, 844);
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-find-replace').click();
    const query = page.getByTestId('input-find-text');
    const replace = page.getByTestId('input-replace-text');
    const initial = (await query.boundingBox())!;
    await query.fill('stitch');
    await replace.fill('seam');
    await expect(page.getByTestId('btn-replace-apply')).toBeEnabled();
    expect((await query.boundingBox())!.width).toBe(initial.width);
    await page.getByTestId('btn-edit-open-rules').click();
    for (const width of [390, 320]) {
      await page.setViewportSize({ width, height: 844 });
      const first = (await query.boundingBox())!;
      const second = (await replace.boundingBox())!;
      expect(second.x).toBe(first.x);
      expect(second.width).toBe(first.width);
      const nav = (await page.getByTestId('find-case-sensitive').boundingBox())!;
      const toggles = page.getByTestId('edit-rules-pane').locator('button[aria-pressed]');
      expect(await toggles.count()).toBeGreaterThan(1);
      for (const toggle of await toggles.all()) expect((await toggle.boundingBox())!.height).toBe(nav.height);
    }
  });
});

test('PDF and inspector docks share aligned headings and name their contents once', async ({ page }) => {
  await openStudio(page, { width: 1024, height: 768 });
  await importPdfFromWelcome(page, 'source.pdf', buildSamplePdf({ title }), title);
  await dismissVisibleNotices(page);
  await page.getByTestId('status-inspector-toggle').click();
  const headings = page.locator('[data-q-slot="pane-header"] h2');
  await expect(headings).toHaveCount(2);
  const panels = await headings.evaluateAll((titles) => titles.map((heading) => {
    const style = getComputedStyle(heading);
    const header = heading.closest('[data-q-slot="pane-header"]')!;
    return [style.fontSize, style.fontWeight, heading.getBoundingClientRect().y, header.getBoundingClientRect().bottom];
  }));
  expect(panels[0]).toEqual(panels[1]);
  await expect(page.getByTestId('left-pane').locator('[data-q-slot="pane-header"]')).toHaveText(await headings.first().innerText());
});
