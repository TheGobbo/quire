import type { Page } from '@playwright/test';
import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio, revealTreeRow } from './helpers';

/**
 * The chapter tree of a 3,000-chapter book mounts what is on screen, before and after the book
 * is split into folders, and every tree behaviour reaches rows that were not mounted: keyboard
 * movement, type-ahead, focus across a scroll, selection, the exclude toggle and the ARIA
 * position of each row. Bounds are DOM counts, never time, so a busy machine cannot flake them.
 */

const CHAPTERS = 3000;
const TITLE = 'Three Thousand Folios';

/**
 * Upper bounds with about three times the headroom over what a 1366x768 window mounts (31 rows
 * and 575 left pane elements when written). Rendering every chapter mounted 3,000 rows and
 * 51,000 pane elements, so a regression to that overshoots these by more than twenty times.
 */
const MAX_ROWS = 90;
const MAX_PANE_ELEMENTS = 2000;
/** Selecting a chapter or toggling a folder touches a few rows, not the book. */
const MAX_MUTATED_NODES = 600;

async function paneCounts(page: Page) {
  return page.getByTestId('left-pane').evaluate((pane) => ({
    rows: pane.querySelectorAll('[role="treeitem"]').length,
    elements: pane.querySelectorAll('*').length,
  }));
}

async function expectWindowed(page: Page, label: string) {
  const counts = await paneCounts(page);
  expect(counts.rows, `${label}: mounted tree rows`).toBeLessThanOrEqual(MAX_ROWS);
  expect(counts.rows, `${label}: some rows mounted`).toBeGreaterThan(10);
  expect(counts.elements, `${label}: left pane elements`).toBeLessThanOrEqual(MAX_PANE_ELEMENTS);
}

/** Added plus removed element nodes in the left pane while `action` runs. */
async function mutatedNodes(page: Page, action: () => Promise<void>): Promise<number> {
  await page.getByTestId('left-pane').evaluate((pane) => {
    const w = window as unknown as { __treeMutations: number; __treeObserver?: MutationObserver };
    w.__treeMutations = 0;
    w.__treeObserver = new MutationObserver((records) => {
      for (const r of records) w.__treeMutations += r.addedNodes.length + r.removedNodes.length;
    });
    w.__treeObserver.observe(pane, { childList: true, subtree: true });
  });
  await action();
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  return page.evaluate(() => {
    const w = window as unknown as { __treeMutations: number; __treeObserver?: MutationObserver };
    w.__treeObserver?.disconnect();
    return w.__treeMutations;
  });
}

async function scrollPane(page: Page, fraction: number) {
  await page.getByTestId('left-pane-scroll').evaluate((el, f) => {
    el.scrollTop = (el.scrollHeight - el.clientHeight) * f;
  }, fraction);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

test.describe('Large book chapter tree', () => {
  test.setTimeout(600_000);

  test('a 3,000-chapter tree mounts only the rows in view and keeps every behaviour', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(
      page,
      'three-thousand.epub',
      buildSampleEpub({ title: TITLE, chapters: CHAPTERS, paragraphsPerChapter: 1 }),
      TITLE,
    );
    const tree = page.getByTestId('literary-tree');
    await expect(tree.locator('[role="treeitem"]').first()).toBeVisible({ timeout: 120_000 });

    // One book: the literary tree holds its first window of chapters and mounts a screenful.
    await expectWindowed(page, 'one book');
    const firstRow = tree.locator('[role="treeitem"]').first();
    await expect(firstRow).toHaveAttribute('aria-posinset', '1');
    await expect(firstRow).toHaveAttribute('aria-level', '1');
    const loaded = Number(await firstRow.getAttribute('aria-setsize'));
    await scrollPane(page, 1);
    await expect(tree.locator('[role="treeitem"]').last()).toHaveAttribute('aria-posinset', String(loaded));
    await expectWindowed(page, 'one book scrolled to the end');
    await scrollPane(page, 0);

    // Split into Books opens without mounting the book in the Studio's tree.
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(dialog.locator('[data-testid^="split-here-"]').first()).toBeVisible({ timeout: 120_000 });
    await expectWindowed(page, 'Split into Books open');

    // Four books: the folders load every chapter and still mount what is in view.
    for (const n of [2, 6, 10]) await dialog.locator('[data-testid^="split-here-"]').nth(n).click();
    await page.getByTestId('confirm-split-books').click();
    await expect(dialog).toBeHidden({ timeout: 120_000 });
    const book4 = page.getByTestId('book-tree-4');
    await expect(book4.locator('[role="treeitem"]').first()).toBeVisible({ timeout: 120_000 });
    // No folder still waits for chapters beyond the first tree window.
    await expect(tree.locator('[role="status"]')).toHaveCount(0, { timeout: 120_000 });
    await expectWindowed(page, 'four Book folders');
    const book4Size = Number(await book4.locator('[role="treeitem"]').first().getAttribute('aria-setsize'));
    expect(book4Size, 'chapters in Book 4').toBeGreaterThan(2900);

    // Keyboard: End reaches the book's last chapter, which was not mounted; Home comes back.
    const book4First = book4.locator('[role="treeitem"]').first();
    await book4First.locator('[class*="treeRow"]').click();
    await expect(book4First).toBeFocused();
    await page.keyboard.press('End');
    const focused = page.locator(':focus');
    await expect(focused).toContainText(`Chapter ${CHAPTERS}:`);
    await expect(focused).toHaveAttribute('aria-posinset', String(book4Size));
    await page.keyboard.press('ArrowUp');
    await expect(focused).toContainText(`Chapter ${CHAPTERS - 1}:`);
    await page.keyboard.press('Home');
    await expect(focused).toHaveAttribute('aria-posinset', '1');
    await expectWindowed(page, 'after End and Home');

    // Focus survives scrolling its row out of view and back.
    await page.keyboard.press('ArrowDown');
    const focusedId = (await focused.getAttribute('data-testid'))!;
    await scrollPane(page, 0.5);
    await expect(page.getByTestId(focusedId)).toBeFocused();
    await scrollPane(page, 0);
    await expect(page.getByTestId(focusedId)).toBeFocused();

    // Type-ahead finds a chapter far below the window.
    await page.getByTestId(focusedId).scrollIntoViewIfNeeded();
    await page.keyboard.type('Chapter 2500', { delay: 20 });
    await expect(focused).toContainText('Chapter 2500:');

    // Enter opens the focused chapter; the selection stays mounted while scrolled away.
    const farId = (await focused.getAttribute('data-testid'))!;
    const selectMutations = await mutatedNodes(page, async () => {
      await page.keyboard.press('Enter');
      await expect(page.getByTestId(farId)).toHaveAttribute('aria-selected', 'true');
    });
    expect(selectMutations, 'nodes touched by selecting a chapter').toBeLessThanOrEqual(MAX_MUTATED_NODES);
    await scrollPane(page, 0);
    await expect(page.getByTestId(farId)).toHaveAttribute('aria-selected', 'true');
    await expectWindowed(page, 'selection far away');

    // The exclude toggle works on a row that scrolled into view.
    await scrollPane(page, 0.75);
    const toggle = book4.locator('[data-testid^="toggle-exclude-"]').nth(5);
    const toggleId = (await toggle.getAttribute('data-testid'))!;
    await expect(page.getByTestId(toggleId)).toHaveAttribute('aria-checked', 'true');
    await page.getByTestId(toggleId).click();
    await expect(page.getByTestId('excluded-section')).toBeVisible({ timeout: 60_000 });
    await expectWindowed(page, 'after excluding');

    // A folder toggles without touching the other folders' rows.
    await scrollPane(page, 0);
    const folderMutations = await mutatedNodes(page, async () => {
      await page.getByTestId('book-folder-toggle-1').click();
      await expect(page.getByTestId('book-tree-1')).toHaveCount(0);
      await page.getByTestId('book-folder-toggle-1').click();
      await expect(page.getByTestId('book-tree-1')).toBeVisible();
    });
    expect(folderMutations, 'nodes touched by toggling a folder').toBeLessThanOrEqual(MAX_MUTATED_NODES * 2);

    // The last chapter is reachable by scrolling, as a person would.
    const lastRow = await revealTreeRow(book4, `Chapter ${CHAPTERS}:`);
    await expect(lastRow).toBeVisible();
    await expect(lastRow).toHaveAttribute('aria-posinset', (await lastRow.getAttribute('aria-setsize'))!);
    await expectWindowed(page, 'folders scrolled to the end');
  });
});
