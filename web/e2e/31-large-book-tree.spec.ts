import type { Page } from '@playwright/test';
import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { whilePending } from './pendingOperation';
import {
  chooseSectionAction,
  expectTreesCaughtUp,
  importEpubFromWelcome,
  openStudio,
  openTab,
  revealTreeRow,
} from './helpers';

/**
 * The chapter tree of a 3,000-chapter book mounts what is on screen, before and after the book
 * is split into folders, and every tree behaviour reaches rows that were not mounted: keyboard
 * movement (into and out of a long branch too), type-ahead, focus across a scroll, selection,
 * the exclude toggle and the ARIA position of each row. A folder closing above a tree moves it
 * without a scroll, and the rows that come into view still fill the pane. Bounds are DOM
 * counts, never time, so a busy machine cannot flake them.
 */

const CHAPTERS = 3000;
const TITLE = 'Three Thousand Folios';

/**
 * Upper bounds for this spec's left pane at 1366x768: off-screen open Book folders mount zero rows
 * (retaining at most the single selected or focused row), so mounted DOM nodes stay bounded by the
 * viewport plus overscan regardless of how many folders exist. Rendering every chapter mounted
 * 3,000 rows and 51,000 pane elements, over thirty times these bounds.
 */
const MAX_ROWS = 90;
const MAX_PANE_ELEMENTS = 1800;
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
    const w = window as unknown as {
      __treeMutations: number;
      __treeObserver?: MutationObserver;
    };
    w.__treeMutations = 0;
    w.__treeObserver = new MutationObserver((records) => {
      for (const r of records) w.__treeMutations += r.addedNodes.length + r.removedNodes.length;
    });
    w.__treeObserver.observe(pane, { childList: true, subtree: true });
  });
  await action();
  await expectTreesCaughtUp(page);
  return page.evaluate(() => {
    const w = window as unknown as {
      __treeMutations: number;
      __treeObserver?: MutationObserver;
    };
    w.__treeObserver?.disconnect();
    return w.__treeMutations;
  });
}

/** The lowest edge of the tree rows the left pane shows, and the pane's own edges. */
async function paneFill(page: Page) {
  return page.getByTestId('left-pane-scroll').evaluate((pane) => {
    const box = pane.getBoundingClientRect();
    const bottoms = Array.from(pane.querySelectorAll('[role="treeitem"]'))
      .map((row) => row.getBoundingClientRect())
      .filter((r) => r.bottom > box.top && r.top < box.bottom)
      .map((r) => r.bottom);
    return {
      rowsBottom: Math.max(0, ...bottoms),
      paneBottom: box.bottom,
      scrollTop: pane.scrollTop,
    };
  });
}

async function scrollPane(page: Page, fraction: number) {
  await page.getByTestId('left-pane-scroll').evaluate((el, f) => {
    el.scrollTop = (el.scrollHeight - el.clientHeight) * f;
  }, fraction);
  await expectTreesCaughtUp(page);
}

test.describe('Large book chapter tree', () => {
  test.setTimeout(600_000);

  test('a 3,000-chapter tree mounts only the rows in view and keeps every behaviour', async ({ page }) => {
    // Inspect both transports. A dialog-only tree read would leave the navigator window unchanged.
    const fullReads: number[] = [];
    await page.exposeFunction('recordTreeRead', (limit: number) => {
      if (limit >= CHAPTERS) fullReads.push(limit);
    });
    await page.addInitScript(() => {
      Worker.prototype.postMessage = new Proxy(Worker.prototype.postMessage, {
        apply(post, worker, args) {
          const limit = args[0]?.args?.[0]?.inspect_structure?.tree_limit;
          if (limit) void (window as Window & { recordTreeRead: (n: number) => void }).recordTreeRead(limit);
          return Reflect.apply(post, worker, args);
        },
      });
    });
    page.on('request', (request) => {
      if (!request.url().endsWith('/mcp')) return;
      const params = request.postDataJSON()?.params;
      const limit = params?.arguments?.tree_limit;
      if (params?.name === 'inspect_structure' && limit >= CHAPTERS) fullReads.push(limit);
    });
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(
      page,
      'three-thousand.epub',
      buildSampleEpub({
        title: TITLE,
        chapters: CHAPTERS,
        paragraphsPerChapter: 1,
      }),
      TITLE,
    );
    const tree = page.getByTestId('literary-tree');
    await expect(tree.locator('[role="treeitem"]').first()).toBeVisible({
      timeout: 120_000,
    });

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

    // The stepper needs only chapter reads. Organize makes a full request for its own list,
    // which also proves the request counter is observing this runtime.
    await openTab(page, 'manuscript');
    const position = page.getByTestId('text-chapter-position');
    await expect(position).toHaveText('Ch. 1 / 3,000');
    await page.getByTestId('text-next-chapter').click();
    await expect(position).toHaveText('Ch. 2 / 3,000');
    await page.getByTestId('text-prev-chapter').click();
    await expect(position).toHaveText('Ch. 1 / 3,000');
    expect(fullReads).toEqual([]);
    await page.getByTestId('ribbon-organize').click();
    const list = page.getByTestId('organize-list');
    await expect(list).toBeVisible({ timeout: 120_000 });
    expect(fullReads.length).toBeGreaterThan(0);
    const mounted = list.locator('[data-testid^="organize-row-"]');
    expect(await mounted.count()).toBeLessThan(MAX_ROWS);
    await list.evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await expect(page.getByTestId('organize-row-3000')).toBeInViewport();
    expect(await mounted.count()).toBeLessThan(MAX_ROWS);
    await page.getByTestId('organize-close').click();
    await expect(firstRow).toHaveAttribute('aria-setsize', String(loaded));

    // A write refreshes the navigator's first window. It keeps the dialog at the edited row.
    await page.getByTestId('ribbon-organize').click();
    await list.evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await page.getByTestId('organize-check-3000').click();
    await page.getByTestId('organize-title-3000').click();
    const lastTitle = 'Last folio';
    await page.getByTestId('organize-input-3000').fill(lastTitle);
    await page.getByTestId('organize-input-3000').press('Enter');
    await expect(page.getByTestId('organize-title-3000')).toHaveText(lastTitle);
    await expect(page.getByTestId('organize-check-3000')).toBeChecked();
    await expect(page.getByTestId('organize-row-3000')).toBeInViewport();
    await page.getByTestId('organize-close').click();
    const refreshed = Number(await firstRow.getAttribute('aria-setsize'));
    expect(refreshed).toBeLessThan(CHAPTERS);
    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(dialog.locator('[data-testid^="split-here-"]').first()).toBeVisible({ timeout: 120_000 });
    await expectWindowed(page, 'Split into Books open');
    await expect(firstRow, 'chapters loaded while Split into Books is open').toHaveAttribute(
      'aria-setsize',
      String(refreshed),
    );

    // Books of a few hundred chapters each: the folders load every chapter and still mount what
    // is in view.
    // The largest target the field takes; the dialog may open on the last target used.
    const target = page.getByTestId('split-target-pages');
    await target.fill('1200');
    await target.blur();
    await expect(target).toHaveValue('1200');
    // Suggest applies the suggestion worked out for the target, which arrives after the field
    // changes: wait for the one for 1,200 pages (five books) before pressing it.
    await expect(dialog.getByTestId('split-suggestion-summary').first()).toContainText(/^5 books/i);
    await page.getByTestId('split-suggest').click();
    await page.getByTestId('confirm-split-books').click();
    await expect(dialog).toBeHidden({ timeout: 120_000 });
    await expect(page.getByTestId('book-tree-1').locator('[role="treeitem"]').first()).toBeVisible({
      timeout: 120_000,
    });
    // No folder still waits for chapters beyond the first tree window.
    await expect(tree.locator('[role="status"]')).toHaveCount(0, {
      timeout: 120_000,
    });
    const books = await page.locator('[data-testid^="book-tree-"]').count();
    expect(books, 'Book folders').toBe(5);
    await scrollPane(page, 0);
    await expectWindowed(page, 'Book folders');
    // Off-screen open Book folders mount zero rows until scrolled into view.
    for (let b = 2; b <= books; b += 1) {
      await expect(
        page.getByTestId(`book-tree-${b}`).locator('[role="treeitem"]'),
        `off-screen Book ${b} mounts zero rows`,
      ).toHaveCount(0);
    }
    const setSize = async (book: number) => {
      const bookTree = page.getByTestId(`book-tree-${book}`);
      await bookTree.evaluate((el) => el.scrollIntoView({ block: 'start' }));
      await expectTreesCaughtUp(page);
      return Number(
        await bookTree.locator('[role="treeitem"]').first().getAttribute('aria-setsize'),
      );
    };
    expect(await setSize(1), 'chapters in Book 1').toBeGreaterThan(300);
    expect(await setSize(2), 'chapters in Book 2').toBeGreaterThan(300);

    // Closing Book 1 pulls Book 2 up without a scroll: its rows fill the pane at once, and the
    // other folders' rows are not touched.
    await scrollPane(page, 0);
    const folderMutations = await mutatedNodes(page, async () => {
      await page.getByTestId('book-folder-toggle-1').click();
      await expect(page.getByTestId('book-tree-1')).toHaveCount(0);
      await expect
        .poll(
          async () => {
            const fill = await paneFill(page);
            return fill.rowsBottom >= fill.paneBottom - 1;
          },
          { message: 'Book 2 rows reach the bottom of the pane' },
        )
        .toBe(true);
      expect((await paneFill(page)).scrollTop, 'the pane did not scroll').toBe(0);
      await page.getByTestId('book-folder-toggle-1').click();
      await expect(page.getByTestId('book-tree-1')).toBeVisible();
    });
    expect(folderMutations, 'nodes touched by toggling a folder').toBeLessThanOrEqual(MAX_MUTATED_NODES * 2);
    await expectWindowed(page, 'after toggling a folder');

    // Group Book 1's first 300 chapters into a Part: a branch taller than the pane.
    const book1 = page.getByTestId('book-tree-1');
    await book1.locator('[role="treeitem"]').first().locator('[class*="treeRow"]').click();
    await chooseSectionAction(page, 1, 'group');
    const picker = page.getByTestId('group-node-picker');
    const member300 = picker.getByRole('checkbox', { name: /^Chapter 300:/ });
    // The picker lists Book 1's chapters in order, in rows of one height: scroll to the 300th.
    await picker.evaluate((el) => {
      const boxes = [...el.querySelectorAll('[role="checkbox"]')].map((c) => c.getBoundingClientRect());
      const pitch = boxes[1].top - boxes[0].top;
      el.scrollTop = 299 * pitch - el.clientHeight / 2;
    });
    await member300.click();
    await page.getByTestId('btn-fill-group-range').click();
    await page.getByTestId('group-title-input').fill('Part One');
    await page.getByTestId('confirm-group-nodes').click();
    await expect(page.getByTestId('group-nodes-dialog')).toBeHidden({
      timeout: 60_000,
    });
    const part = book1.locator('[role="treeitem"]', { hasText: 'Part One' });
    await expect(part).toHaveAttribute('aria-expanded', 'true');

    // ArrowLeft from the Part's last chapter reaches the Part, which is far above and not mounted.
    const lastChild = await revealTreeRow(book1, 'Chapter 300:');
    await expect(lastChild).toHaveAttribute('aria-level', '2');
    await expect(lastChild).toHaveAttribute('aria-posinset', '300');
    await lastChild.locator('[class*="treeRow"]').click();
    await expect(lastChild).toBeFocused();
    await expect(
      page.getByTestId(`book-tree-1`).locator('[role="treeitem"]', { hasText: 'Chapter 1:' }),
    ).toHaveCount(0);
    const focused = page.locator(':focus');
    await page.keyboard.press('ArrowLeft');
    await expect(focused).toContainText('Part One');
    await expect(focused).toHaveAttribute('aria-level', '1');

    // ArrowRight on the open Part reaches its first chapter, scrolled away and not mounted, while
    // other chapters of the Part (the selected one too) are mounted.
    await page.getByTestId('left-pane-scroll').evaluate((el) => {
      el.scrollTop += el.clientHeight * 6;
    });
    await expectTreesCaughtUp(page);
    await expect(book1.locator('[role="treeitem"]', { hasText: 'Chapter 1:' })).toHaveCount(0);
    await expect(book1.locator('[role="treeitem"][aria-level="2"]').first()).toBeAttached();
    await expect(focused).toContainText('Part One');
    await page.keyboard.press('ArrowRight');
    await expect(focused).toContainText('Chapter 1:');
    await expect(focused).toHaveAttribute('aria-level', '2');
    await expect(focused).toHaveAttribute('aria-posinset', '1');
    await expectWindowed(page, 'after moving through the Part');

    // Keyboard: End reaches the last book's last chapter, which was not mounted; Home comes back.
    const lastBook = page.getByTestId(`book-tree-${books}`);
    const lastSize = await setSize(books);
    const lastFirst = lastBook.locator('[role="treeitem"]').first();
    await lastFirst.scrollIntoViewIfNeeded();
    await lastFirst.locator('[class*="treeRow"]').click();
    await expect(lastFirst).toBeFocused();
    await page.keyboard.press('End');
    await expect(focused).toHaveAttribute('data-testid', `tree-node-${CHAPTERS}`);
    await expect(focused).toContainText(lastTitle);
    await expect(focused).toHaveAttribute('aria-posinset', String(lastSize));
    await page.keyboard.press('ArrowUp');
    await expect(focused).toContainText(`Chapter ${CHAPTERS - 1}:`);
    await page.keyboard.press('Home');
    await expect(focused).toHaveAttribute('aria-posinset', '1');
    await expectWindowed(page, 'after End and Home');

    // Focus survives scrolling its row out of view and back.
    await page.keyboard.press('ArrowDown');
    const focusedId = (await focused.getAttribute('data-testid'))!;
    await scrollPane(page, 0);
    await expect(page.getByTestId(focusedId)).toBeFocused();
    await page.getByTestId(focusedId).scrollIntoViewIfNeeded();
    await expect(page.getByTestId(focusedId)).toBeFocused();

    // Type-ahead finds a chapter far below the window.
    const farChapter = `Chapter ${CHAPTERS - 50}`;
    await page.keyboard.type(farChapter, { delay: 20 });
    await expect(focused).toContainText(`${farChapter}:`);

    // Enter opens the focused chapter; the selection stays mounted while scrolled away.
    const farId = (await focused.getAttribute('data-testid'))!;
    const selectMutations = await mutatedNodes(page, async () => {
      await page.keyboard.press('Enter');
      await expect(page.getByTestId(farId)).toHaveAttribute('aria-selected', 'true');
    });
    expect(selectMutations, 'nodes touched by selecting a chapter').toBeLessThanOrEqual(MAX_MUTATED_NODES);
    await scrollPane(page, 0);
    await expect(page.getByTestId(farId)).toHaveAttribute('aria-selected', 'true');
    // Off-screen folders without the selected or focused row mount zero rows; the last folder keeps
    // only the selected/focused row mounted while scrolled away.
    for (let b = 2; b < books; b += 1) {
      await expect(
        page.getByTestId(`book-tree-${b}`).locator('[role="treeitem"]'),
        `off-screen Book ${b} mounts zero rows`,
      ).toHaveCount(0);
    }
    await expect(
      lastBook.locator('[role="treeitem"]'),
      'off-screen Book with selection mounts only that row',
    ).toHaveCount(1);
    await expectWindowed(page, 'selection far away');

    // The exclude toggle works on a row that scrolled into view.
    await scrollPane(page, 0.95);
    // A toggle in view: rows in view stay mounted while nothing scrolls.
    const toggleId = await lastBook.evaluate((tree) => {
      const view = tree.closest('[data-testid="left-pane-scroll"]')!.getBoundingClientRect();
      const toggles = Array.from(tree.querySelectorAll<HTMLElement>('[data-testid^="toggle-exclude-"]'));
      const inView = toggles.find((t) => {
        const box = t.getBoundingClientRect();
        return box.top >= view.top && box.bottom <= view.bottom;
      });
      return inView?.dataset.testid ?? '';
    });
    expect(toggleId, 'an exclude toggle in view').not.toBe('');
    await expect(page.getByTestId(toggleId)).toHaveAttribute('aria-checked', 'true');
    await page.getByTestId(toggleId).click();
    await expect(page.getByTestId('excluded-section')).toBeVisible({
      timeout: 60_000,
    });
    await expectWindowed(page, 'after excluding');

    // The last chapter is reachable by scrolling, as a person would.
    const lastRow = await revealTreeRow(lastBook, lastTitle);
    await expect(lastRow).toBeVisible();
    await expect(lastRow).toHaveAttribute('aria-posinset', (await lastRow.getAttribute('aria-setsize'))!);
    await expectWindowed(page, 'folders scrolled to the end');
  });
});

test.describe('Chapter inclusion focus', () => {
  test.beforeEach(async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    const chapters = Array.from({ length: 64 }, (_, i) =>
      `# ${i % 2 ? 'Bay' : 'Arrival'}\n\nLantern ${i + 1}.\n`,
    );
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'Coast.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(chapters.join('\n')),
    });
  });

  async function splitAndSelect(page: Page) {
    const id = (name: string) => page.getByTestId(name);
    await id('tree-node-3').click();
    await chooseSectionAction(page, 3, 'startBook');
    await id('book-tree-1').getByTestId('tree-node-2').click();
    await id('ribbon-tab-manuscript').click();
    await expect(id('block-prose-2-0')).toContainText('Lantern 2.');
    return id;
  }

  test('a focused chapter follows its print group through exclusion, undo, redo and inclusion', async ({ page }) => {
    const id = await splitAndSelect(page);
    const toggle = id('toggle-exclude-2');
    const checkGroup = async (excluded: boolean) => {
      const group = id(excluded ? 'excluded-tree' : 'book-tree-1');
      await expect(group.getByTestId('tree-node-2')).toHaveAttribute('aria-selected', 'true');
      await expect(toggle).toHaveAttribute('aria-checked', String(!excluded));
      await expect(toggle).toBeEnabled();
      await expect(toggle).toBeFocused();
      await expect(toggle).toBeInViewport({ ratio: 1 });
      await expect(id('block-prose-2-0')).toContainText('Lantern 2.');
    };

    await toggle.press('Enter');
    await checkGroup(true);
    await page.keyboard.press('Control+z');
    await checkGroup(false);
    await page.keyboard.press('Control+y');
    await checkGroup(true);
    await page.keyboard.press('Space');
    await checkGroup(false);
    await expect(id('excluded-section')).toHaveCount(0);

    // A later scroll is deliberate. The tree keeps the focused row mounted offscreen.
    await whilePending(page, 'organize', () => toggle.press('Enter'), async () => {
      await scrollPane(page, 0.5);
      await expect(toggle).not.toBeInViewport();
    });
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await expect(toggle).toBeFocused();
    await expect(toggle).not.toBeInViewport();
  });

  test('a late move respects a different focus target and a collapsed destination', async ({ page }) => {
    const id = await splitAndSelect(page);
    const nextBook = id('book-folder-toggle-2');
    const excluded = id('excluded-section-toggle');
    await whilePending(page, 'organize', () => id('toggle-exclude-2').press('Enter'), async () => {
      await page.keyboard.press('Tab');
      await expect(nextBook).toBeFocused();
    });
    await expect(excluded).toHaveAttribute('aria-expanded', 'true');
    await expect(nextBook).toBeFocused();
    await expect(nextBook).toBeInViewport();

    await excluded.click();
    await scrollPane(page, 0);
    await id('toggle-exclude-4').click();
    await expect(excluded).toContainText('(2)');
    await expect(excluded).toBeFocused();
    await expect(excluded).toHaveAttribute('aria-expanded', 'false');
    await expect(id('block-prose-2-0')).toContainText('Lantern 2.');
  });

  test('pending inclusion changes keep focus until the user moves it', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const toggle = id('toggle-exclude-2');
    // Tab moves on to the next row's first control, its Section Menu.
    const next = id('section-menu-3');
    await whilePending(page, 'organize', () => toggle.press('Enter'), async () => {
      await expect(toggle).toHaveAttribute('aria-busy', 'true');
      await expect(toggle).toBeDisabled();
      await expect(toggle).toBeFocused();
      await page.keyboard.press('Space');
      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();
    });
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await expect(toggle).toBeEnabled();
    await expect(next).toBeFocused();
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-checked', 'true');
    await expect(toggle).toBeFocused();
  });
});

test('Group chapters reaches the last sibling without expanding the sidebar window', async ({ page }) => {
  await openStudio(page);
  const title = 'Long outline';
  const book = buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 1 });
  await importEpubFromWelcome(page, 'outline.epub', book, title);
  const more = page.getByTestId('btn-load-more-nodes');
  const before = await more.innerText();
  await page.getByTestId('tree-node-2').click();
  await openTab(page, 'manuscript');
  await chooseSectionAction(page, 2, 'group');
  const picker = page.getByTestId('group-node-picker');
  await expect(picker.getByRole('checkbox').first()).toBeVisible();
  await picker.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  const last = picker.getByRole('checkbox', { name: /^Chapter 240:/ });
  await expect(last).toBeInViewport();
  await page.keyboard.press('Escape');
  await expect(picker).toBeHidden();
  await expect(more).toHaveText(before);

  await chooseSectionAction(page, 2, 'group');
  await expect(picker.getByRole('checkbox').first()).toBeVisible();
  await picker.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await last.click();
  await page.getByTestId('btn-fill-group-range').click();
  await expect(page.getByTestId('group-nodes-dialog')).toContainText('239 selected');
  await page.getByTestId('group-title-input').fill('Later chapters');
  await page.getByTestId('confirm-group-nodes').click();
  await expect(picker).toBeHidden();
  const outline = page.getByTestId('literary-tree');
  await expect(outline.getByText('Later chapters', { exact: true })).toBeVisible();
  await expect(more).toHaveCount(0);
  await expect(outline.locator('[aria-level="2"]').first()).toHaveAttribute('aria-setsize', '239');
});

test.describe('Group Nodes on touch screens', () => {
  test.use({ hasTouch: true });

  test('the focused chapter stays in view when member rows change height', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    const title = 'Forty Folios';
    const book = buildSampleEpub({ title, chapters: 40, paragraphsPerChapter: 1 });
    await importEpubFromWelcome(page, 'forty.epub', book, title);
    await page.getByTestId('ribbon-tab-manuscript').tap();
    await page.getByTestId('ribbon-organize').tap();
    await page.getByTestId('organize-check-1').tap();
    await page.getByTestId('organize-group').tap();
    const picker = page.getByTestId('group-node-picker');
    const rows = picker.getByRole('checkbox');
    await expect(rows.nth(1)).toBeVisible();
    const pitch = () => rows.evaluateAll(([a, b]) => b.getBoundingClientRect().top - a.getBoundingClientRect().top);
    const stacked = await pitch();

    // Near the middle the old pixel offset would hide the focused row. At the end
    // it would be past the new list height and unmount the entire window.
    for (const chapter of [14, 40]) {
      await picker.evaluate((el, top) => { el.scrollTop = top; }, (chapter - 1) * stacked);
      const member = picker.getByRole('checkbox', { name: new RegExp('^Chapter ' + chapter + ':') });
      await expect(member).toBeInViewport();
      await member.focus();
      for (const width of [500, 390]) {
        await page.setViewportSize({ width, height: 844 });
        if (width === 500) await expect.poll(pitch).toBeLessThan(stacked);
        else await expect.poll(pitch).toBe(stacked);
        await expect(member).toBeFocused();
        await expect(member).toBeInViewport({ ratio: 1 });
      }
    }
  });
});
