import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { chooseSectionAction, importEpubFromWelcome, openStudio, openTab } from './helpers';

interface AuditReport {
  clippedControls: Array<{ testId: string | null; reason: string; text: string }>;
  horizontalOverflows: Array<{ testId: string | null; scrollWidth: number; clientWidth: number }>;
  contrastIssues: Array<{ testId: string | null; ratio: number }>;
  overlappingControls: Array<{ a: string | null; b: string | null }>;
  occludedControls: Array<{ testId: string | null; coveredBy: string | null }>;
  runtimeErrors: string[];
}

async function auditLayout(page: Page): Promise<AuditReport> {
  return page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );
}

async function expectCleanAudit(page: Page, context: string) {
  await expect(page.getByTestId('busy-overlay')).toBeHidden({ timeout: 30_000 });
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '', { timeout: 30_000 });
  const report = await auditLayout(page);
  expect(report.clippedControls, `${context} clipped`).toEqual([]);
  expect(report.horizontalOverflows, `${context} overflow`).toEqual([]);
  expect(report.contrastIssues, `${context} contrast`).toEqual([]);
  expect(report.overlappingControls, `${context} overlaps`).toEqual([]);
  expect(report.occludedControls, `${context} occluded`).toEqual([]);
  expect(report.runtimeErrors, `${context} runtimeErrors`).toEqual([]);
}

const SAMPLE_OUTLINE_MD = [
  '---',
  'title: Boundary Proof',
  'author: Ada Binder',
  '---',
  '',
  '# Prologue',
  '',
  'Opening lines of the prologue.',
  '',
  '## ',
  '',
  'More opening prose after an empty subheading.',
  '',
  '## Second Movement',
  '',
  'Prose under the second movement heading.',
  '',
  '# ',
  '',
  'Body of the untitled first chapter.',
  '',
  '# ',
  '',
  'Body of the untitled second chapter.',
  '',
  '# Colophon {#colophon .unnumbered}',
  '',
  'Set in Liberation Serif.',
  '',
].join('\n');

test.describe('Chapter Boundaries, Untitled Labels & Structure Decision', () => {
  test('displays untitled chapter labels, strips Pandoc attrs, shows StructureDecision, and runs Split at Heading + Merge with Previous + Undo cleanly', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 768 });

    await page.getByTestId('input-import-file').setInputFiles({
      name: 'boundary-proof.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(SAMPLE_OUTLINE_MD, 'utf8'),
    });
    await expect(page.getByTestId('project-title')).toHaveText('Boundary Proof', {
      timeout: 30_000,
    });

    // 1. Canonical untitled chapters render localized ordinal labels (the Prologue is front
    //    matter, so the two untitled chapters render as Chapter 1 and Chapter 2), empty
    //    subheading was dropped, and Colophon has no raw Pandoc `{#colophon .unnumbered}`.
    const treeNodes = page.locator('[data-testid^="tree-node-"]');
    await expect(treeNodes).toHaveCount(4);
    await expect(treeNodes.nth(0)).toContainText('Prologue');
    await expect(treeNodes.nth(1)).toContainText('Chapter 1');
    await expect(treeNodes.nth(2)).toContainText('Chapter 2');
    await expect(treeNodes.nth(3)).toContainText('Colophon');
    await expect(treeNodes.nth(3)).not.toContainText('{#colophon');

    // 2. Craft Inspector surfaces the observable StructureDecision readout.
    await page.getByTestId('status-inspector-toggle').click();
    const decision = page.getByTestId('inspector-structure-decision');
    await expect(decision).toContainText('4 chapters');
    await decision.hover();
    const tip = page.getByRole('tooltip');
    for (const fact of ['Chapters: 4', 'Untitled chapters: 2', 'Empty subheadings removed: 1']) {
      await expect(tip).toContainText(fact);
    }
    await expectCleanAudit(page, 'inspector-light-desktop');

    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
    });
    await expectCleanAudit(page, 'inspector-dark-desktop');
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });
    await page.getByTestId('craft-inspector-close').click();

    // 3. Text view: Split Prologue at its `## Second Movement` heading block, then Undo. Each
    //    block's Scissors belongs to Split Chapters, so the tool opens first.
    await treeNodes.nth(0).click();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await expect(page.locator('[data-testid^="split-chapter-"]')).toHaveCount(0);
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-split-chapters').click();
    await expect(page.getByTestId('split-chapters-panel')).toBeVisible();

    const headingCard = page.locator('[data-testid^="block-card-"]').filter({
      hasText: /Second Movement/,
    }).first();
    await headingCard.hover();
    const splitBtn = headingCard.locator('[data-testid^="split-chapter-"]');
    await expect(splitBtn).toBeVisible();
    await expect(splitBtn).toBeEnabled();
    await expectCleanAudit(page, 'text-view-split-button');

    await splitBtn.click();
    await expect(treeNodes).toHaveCount(5);
    await expect(treeNodes.nth(1)).toContainText('Second Movement');
    await expect(page.getByTestId('text-edit-view')).toContainText(
      'Prose under the second movement heading.',
    );

    await page.getByTestId('btn-undo').click();
    await expect(treeNodes).toHaveCount(4);
    await page.getByTestId('btn-edit-review-close').click();
    await expect(page.getByTestId('split-chapters-panel')).toBeHidden();

    // 4. The paper's top seam: Merge untitled Chapter 2 up into untitled Chapter 1, verify
    //    compile, then Undo back to 4 chapters.
    const seamTop = page.getByTestId('seam-top');
    const mergeBtn = page.getByTestId('seam-merge-up');

    // The first chapter (Prologue) has no chapter above it, so no top seam and no Merge Up.
    await treeNodes.nth(0).click();
    await expect(page.getByTestId('title-slip')).toContainText('Prologue');
    await expect(seamTop).toHaveCount(0);
    await expect(mergeBtn).toHaveCount(0);

    // Untitled Chapter 2 merges cleanly into Chapter 1.
    await treeNodes.nth(2).click();
    await expect(seamTop).toHaveAttribute('data-seam-kind', 'chapter');
    await expect(mergeBtn).toBeEnabled();
    await expectCleanAudit(page, 'text-view-seam-merge-enabled');

    await mergeBtn.click();
    await expect(treeNodes).toHaveCount(3);
    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    const afterMergeTelemetry = await page.evaluate(() =>
      window.__quireAgent.waitForCompile(30_000),
    );
    expect(afterMergeTelemetry.compileState).toBe('ready');
    expect(afterMergeTelemetry.pages).toBeGreaterThan(0);

    await page.getByTestId('btn-undo').click();
    await expect(treeNodes).toHaveCount(4);

    // 5. Matrix check across opposing extremes: Light + Dark, desktop + compact + phone,
    //    and all 5 locales on the Manuscript ribbon & Text view.
    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      await page.evaluate((loc) => {
        window.localStorage.setItem('quire.locale', loc);
      }, locale);
      await page.reload();
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await page.getByTestId('input-import-file').setInputFiles({
        name: 'boundary-proof.md',
        mimeType: 'text/markdown',
        buffer: Buffer.from(SAMPLE_OUTLINE_MD, 'utf8'),
      });
      await expect(page.getByTestId('project-title')).toHaveText('Boundary Proof', {
        timeout: 30_000,
      });
      await expect(page.getByTestId('busy-overlay')).toBeHidden({ timeout: 30_000 });
      await openTab(page, 'manuscript');
      await expect(page.getByTestId('ribbon-group-nodes')).toBeVisible();

      for (const vp of [
        { width: 1366, height: 768 },
        { width: 1024, height: 768 },
      ]) {
        await page.setViewportSize(vp);
        for (const theme of ['light', 'dark'] as const) {
          await page.evaluate((t) => {
            document.documentElement.dataset.theme = t;
          }, theme);
          await expectCleanAudit(page, `${locale}-${theme}-${vp.width}x${vp.height}`);
        }
      }
    }

    // Phone viewport audit in Light and Dark on German (longest labels) with Text view open.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await expectCleanAudit(page, `de-${theme}-phone-text`);
    }

    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'en');
      document.documentElement.dataset.theme = 'light';
    });
  });

  test('a split between excluded chapters steps from its original position', async ({ page }) => {
    await openStudio(page);
    const title = 'Two bindings';
    await importEpubFromWelcome(page, 'two.epub', buildSampleEpub({
      title, chapters: 10, paragraphsPerChapter: 1,
    }), title);
    const id = (name: string) => page.getByTestId(name);
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-split-books').click();
    await id('split-node-6').hover();
    await id('split-here-6').click();
    await id('confirm-split-books').click();
    await expect(id('split-books-dialog')).toBeHidden();
    for (const chapter of [5, 6]) {
      await id(`toggle-exclude-${chapter}`).click();
      await expect(id(`book-tree-${chapter === 5 ? 1 : 2}`).getByTestId(`tree-node-${chapter}`)).toHaveCount(0);
    }
    await id('ribbon-split-books').click();
    const handle = id('split-handle-2');
    await expect(handle).toHaveAttribute('aria-valuenow', '5');
    await handle.press('ArrowRight');
    await expect(handle).toHaveAttribute('aria-valuenow', '6');
    await handle.press('ArrowLeft');
    await expect(handle).toHaveAttribute('aria-valuenow', '4');
  });

  test('Split into Books reads a long book without loading the Studio tree, keeps its bar lighter than the book, marks what the pointer is on and draws suggested splits on their handles', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 860 });
    const title = 'Two Hundred Forty Chapters';
    await importEpubFromWelcome(
      page,
      'long.epub',
      buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 2 }),
      title,
    );
    await openTab(page, 'manuscript');
    // The tree's first row states how many chapters the Studio has loaded, not how many it mounts.
    const firstTreeRow = page.getByTestId('literary-tree').locator('[role="treeitem"]').first();
    await expect(firstTreeRow).toBeVisible();
    const loadedChapters = () => firstTreeRow.getAttribute('aria-setsize').then(Number);
    const loadedBefore = await loadedChapters();
    expect(loadedBefore).toBeGreaterThan(0);
    expect(loadedBefore).toBeLessThan(240);

    // The dialog places all 240 chapters; the Studio keeps its window of loaded chapters.
    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(page.getByTestId('splits-summary')).toContainText('240 ch', { timeout: 30_000 });
    expect(await loadedChapters()).toBe(loadedBefore);

    // Suggest applies the split worked out for the target on screen. Pressed the moment the target
    // changes, it waits for that suggestion instead of applying the one for the target before.
    const target = dialog.getByTestId('split-target-pages');
    const suggest = page.getByTestId('split-suggest');
    const booksIn = async (testId: string) =>
      Number((await dialog.getByTestId(testId).textContent())?.match(/^(\d+) books?/)?.[1]);
    const suggestedBooks = () => booksIn('split-suggestion-summary');
    await target.fill('96');
    await target.blur();
    await expect(suggest).toBeEnabled({ timeout: 30_000 });
    const booksAt96 = await suggestedBooks();
    await target.fill('48');
    await target.evaluate(async (input) => {
      input.blur();
      await new Promise((resolve) => window.setTimeout(resolve, 0));
      document.querySelector<HTMLButtonElement>('[data-testid="split-suggest"]')?.click();
    });
    await expect(suggest).toBeEnabled({ timeout: 30_000 });
    const booksAt48 = await suggestedBooks();
    expect(booksAt48).toBeGreaterThan(booksAt96);
    expect(await booksIn('splits-summary'), 'the early press applied no suggestion').toBe(1);
    await suggest.click();
    await expect.poll(() => booksIn('splits-summary')).toBe(booksAt48);
    await expect(page.getByTestId('split-segment-3')).toBeVisible();
    const bar = page.getByTestId('split-volume-bar');
    await expect(bar).not.toHaveAttribute('aria-busy', 'true', { timeout: 30_000 });

    // One node per chapter would grow the bar with the book; it grows with its width instead.
    expect(await bar.locator('*').count()).toBeLessThan(240);

    // A suggested split that is in place sits on its handle's line.
    await expect
      .poll(() =>
        bar.evaluate((el) => {
          const centre = (n: Element) => {
            const r = n.getBoundingClientRect();
            return r.left + r.width / 2;
          };
          const lines = [...el.querySelectorAll('[data-testid^="split-handle-"] [class*="handleLine"]')].map(centre);
          const filled = [...el.querySelectorAll('[class*="sugDiamondFilled"]')].map(centre);
          if (lines.length === 0 || filled.length !== lines.length) return Number.POSITIVE_INFINITY;
          return Math.max(...lines.map((x, i) => Math.abs(x - filled[i])));
        }),
      )
      .toBeLessThanOrEqual(0.5);

    // The bar marks the book the pointer is on, which a click there opens.
    const segment = await page.getByTestId('split-segment-2').boundingBox();
    expect(segment).not.toBeNull();
    await page.mouse.move(segment!.x + segment!.width / 2, segment!.y + segment!.height - 4);
    await expect(page.getByTestId('split-segment-2')).toHaveClass(/segmentLinked/);
    await page.mouse.move(segment!.x + segment!.width / 2, segment!.y - 120);
    await expect(page.getByTestId('split-segment-2')).not.toHaveClass(/segmentLinked/);

    // A chapter row marks its chapter on the bar even where chapters are too narrow for a cell.
    await dialog.locator('[data-testid^="split-node-"]').nth(2).hover();
    await expect(page.getByTestId('split-bar-linked-leaf')).toBeVisible();

    // An excluded chapter's notch is marked while the pointer is on it, and only then: moving on
    // to the dense chapters of the same book drops the mark.
    const excludedRow = dialog.locator('[data-testid^="split-node-"]').nth(4);
    const excludedId = (await excludedRow.getAttribute('data-testid'))!.replace('split-node-', '');
    await dialog.getByTestId(`split-toggle-${excludedId}`).click();
    const notch = page.getByTestId(`split-bar-notch-${excludedId}`);
    await expect(notch).toBeVisible();
    await notch.hover();
    await expect(notch).toHaveClass(/excludedNotchLinked/);
    const book1 = await page.getByTestId('split-segment-1').boundingBox();
    expect(book1).not.toBeNull();
    await page.mouse.move(book1!.x + book1!.width * 0.75, book1!.y + book1!.height - 4);
    await expect(page.getByTestId('split-segment-1')).toHaveClass(/segmentLinked/);
    await expect(notch).not.toHaveClass(/excludedNotchLinked/);

    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await dialog.getByTestId('dialog-dirty-discard').click();
    await expect(dialog).toBeHidden();
    expect(await loadedChapters()).toBe(loadedBefore);
  });

  test('Split into Books moves a book edge from a chapter row by pointer and keyboard, offers no move that empties a book, and keeps the bar in step', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 860 });
    const title = 'Edges Everywhere';
    await importEpubFromWelcome(
      page,
      'edges.epub',
      buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 2 }),
      title,
    );
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(page.getByTestId('splits-summary')).toContainText('240 ch', { timeout: 30_000 });
    const target = dialog.getByTestId('split-target-pages');
    await target.fill('48');
    await target.blur();
    const suggest = page.getByTestId('split-suggest');
    await expect(suggest).toBeEnabled({ timeout: 30_000 });
    await suggest.click();
    await expect(page.getByTestId('split-segment-3')).toBeVisible();
    const books = Number((await page.getByTestId('splits-summary').textContent())?.match(/^(\d+) books/)?.[1]);
    expect(books).toBeGreaterThanOrEqual(3);

    const chapterRows = dialog.locator('[data-testid^="split-node-"]');
    const rowId = async (row: Locator) => (await row.getAttribute('data-testid'))!.replace('split-node-', '');
    const up = (id: string) => dialog.getByTestId(`split-edge-up-${id}`);
    const down = (id: string) => dialog.getByTestId(`split-edge-down-${id}`);
    const openBooks = dialog.locator('[data-testid^="split-book-"] button[aria-expanded="true"]');
    const expectOpen = async (bookNum: number) => {
      await expect(dialog.getByTestId(`split-book-${bookNum}`).locator('button[aria-expanded]')).toHaveAttribute(
        'aria-expanded',
        'true',
      );
      await expect(openBooks).toHaveCount(1);
    };
    /** A click low on a book's segment, clear of the handles. */
    const clickSegment = async (bookNum: number) => {
      const box = (await page.getByTestId(`split-segment-${bookNum}`).boundingBox())!;
      await page.mouse.click(box.x + box.width / 2, box.y + box.height - 4);
    };

    // One book open, the first. Its first chapter has no edge to move: no book before it, and
    // moving it down would empty the book. The next chapter can go down only.
    await expectOpen(1);
    const first = await rowId(chapterRows.first());
    await expect(up(first)).toHaveCount(0);
    await expect(down(first)).toHaveCount(0);
    const second = await rowId(chapterRows.nth(1));
    await expect(up(second)).toHaveCount(0);
    await expect(down(second)).toHaveCount(1);

    // A click on the bar opens that book and folds the other. The last chapter of the last book
    // has no edge to move either.
    await clickSegment(books);
    await expectOpen(books);
    const lastRow = chapterRows.filter({ hasText: /^Chapter 240:/ });
    await dialog.getByTestId('split-chapters-list').evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await expect(lastRow).toBeVisible();
    const last = await rowId(lastRow);
    await expect(up(last)).toHaveCount(0);
    await expect(down(last)).toHaveCount(0);

    // Pointer: up on book 2's third chapter moves it and the two above it into book 1. Book 1
    // opens, focus stays on the chapter's row, and the bar's edge moves past it.
    await clickSegment(2);
    await expectOpen(2);
    const handle = page.getByTestId('split-handle-2');
    const handleXBefore = (await handle.boundingBox())!.x;
    const movedRow = chapterRows.nth(2);
    const moved = await rowId(movedRow);
    await movedRow.hover();
    await up(moved).click();
    // The row is now book 1's last: book 1 is open above it (its header scrolled away), book 2 folded below.
    const moved1 = dialog.getByTestId(`split-node-${moved}`);
    await expect(moved1).toBeFocused();
    await expect(dialog.getByTestId('split-book-2').locator('button[aria-expanded]')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    const rowIndex = (testId: string) => dialog.getByTestId(testId).getAttribute('data-row-index').then(Number);
    expect(await rowIndex('split-book-2')).toBe((await rowIndex(`split-node-${moved}`)) + 1);
    await expect.poll(async () => (await handle.boundingBox())!.x).toBeGreaterThan(handleXBefore);
    // Now the last chapter of book 1: it can go back down, and has no book before it.
    await expect(down(moved)).toHaveCount(1);
    await expect(up(moved)).toHaveCount(0);

    // The bar marks the moved chapter inside book 1 while its row is hovered.
    await moved1.hover();
    const mark = (await page.getByTestId('split-bar-linked-leaf').boundingBox())!;
    const book1 = (await page.getByTestId('split-segment-1').boundingBox())!;
    expect(mark.x + mark.width / 2).toBeGreaterThan(book1.x);
    expect(mark.x + mark.width / 2).toBeLessThan(book1.x + book1.width);

    // Keyboard: Right reaches the row's arrow, Enter moves the edge, and focus stays on the row,
    // now the first chapter of book 2, which can go up but not down.
    await moved1.focus();
    await page.keyboard.press('ArrowRight');
    await expect(down(moved)).toBeFocused();
    await page.keyboard.press('Enter');
    await expectOpen(2);
    await expect(moved1).toBeFocused();
    await expect(up(moved)).toHaveCount(1);
    await expect(down(moved)).toHaveCount(0);

    // An excluded chapter moved across the edge keeps its notch in step: its row marks the notch,
    // now at the end of book 1, and leaving the list clears the mark.
    await dialog.getByTestId(`split-toggle-${moved}`).click();
    await moved1.hover();
    await up(moved).click();
    await expect(moved1).toBeFocused();
    const notch = page.getByTestId(`split-bar-notch-${moved}`);
    await moved1.hover();
    await expect(notch).toHaveClass(/excludedNotchLinked/);
    await page.mouse.move(0, 0);
    await expect(notch).not.toHaveClass(/excludedNotchLinked/);
    const book1After = (await page.getByTestId('split-segment-1').boundingBox())!;
    expect((await notch.boundingBox())!.x).toBeLessThan(book1After.x + book1After.width);

    // The open book follows its chapters. With book 4 open, merging book 2 into book 1 keeps the
    // same chapters open, now as book 3; merging the open book into the one before leaves the
    // merged book open, and focus lands on its header.
    await clickSegment(4);
    await expectOpen(4);
    const book4First = await rowId(chapterRows.first());
    await dialog.getByTestId('split-merge-2').click();
    await expectOpen(3);
    await expect(dialog.getByTestId(`split-node-${book4First}`)).toBeVisible();
    await dialog.getByTestId('split-merge-3').click();
    await expectOpen(2);
    await expect(dialog.getByTestId('split-book-2')).toBeFocused();

    // Keyboard Split here: the chapter starts a new book, that book opens, and focus stays on the
    // chapter's row.
    const splitRow = chapterRows.nth(3);
    const splitId = await rowId(splitRow);
    const splitHere = dialog.getByTestId(`split-here-${splitId}`);
    await splitRow.focus();
    for (let i = 0; i < 4 && !(await splitHere.evaluate((el) => el === document.activeElement)); i += 1) {
      await page.keyboard.press('ArrowRight');
    }
    await expect(splitHere).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(dialog.getByTestId(`split-node-${splitId}`)).toBeFocused();
    await expectOpen(3);

    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await dialog.getByTestId('dialog-dirty-discard').click();
    await expect(dialog).toBeHidden();
  });

  test('Split into Books keeps one book of 3,000 chapters open at a time, mounts only the rows in view and loads no chapters into the Studio', async ({
    page,
  }) => {
    test.setTimeout(600_000);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 768 });
    const title = 'Three Thousand Leaves';
    await importEpubFromWelcome(
      page,
      'three-thousand-leaves.epub',
      buildSampleEpub({ title, chapters: 3000, paragraphsPerChapter: 1 }),
      title,
    );
    await openTab(page, 'manuscript');
    const firstTreeRow = page.getByTestId('literary-tree').locator('[role="treeitem"]').first();
    await expect(firstTreeRow).toBeVisible({ timeout: 120_000 });
    const loadedChapters = () => firstTreeRow.getAttribute('aria-setsize').then(Number);
    const loadedBefore = await loadedChapters();
    expect(loadedBefore).toBeGreaterThan(0);
    expect(loadedBefore).toBeLessThan(3000);

    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(page.getByTestId('splits-summary')).toContainText(/3,?000 ch/, { timeout: 120_000 });
    const target = dialog.getByTestId('split-target-pages');
    await target.fill('1200');
    await target.blur();
    const suggest = page.getByTestId('split-suggest');
    await expect(suggest).toBeEnabled({ timeout: 120_000 });
    await suggest.click();
    await expect(page.getByTestId('split-segment-4')).toBeVisible({ timeout: 60_000 });

    // The list mounts the rows in its view and the windowed list's overscan (8 rows each side of
    // 32 px rows), whichever book is open; one book is open at a time.
    const mountedRows = () =>
      dialog.getByTestId('split-chapters-list').evaluate((el) => ({
        rows: el.querySelectorAll('[role="row"]').length,
        window: Math.ceil(el.clientHeight / 32) + 2 * 8 + 1,
      }));
    const openBooks = dialog.locator('[data-testid^="split-book-"] button[aria-expanded="true"]');
    const expectWindowed = async (label: string) => {
      const { rows, window } = await mountedRows();
      expect(rows, `${label}: some rows mounted`).toBeGreaterThan(5);
      expect(rows, `${label}: rows mounted`).toBeLessThanOrEqual(window);
    };
    await expect(openBooks).toHaveCount(1);
    await expect(dialog.getByTestId('split-book-1').locator('button[aria-expanded]')).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    await expectWindowed('book 1 open');

    // Switching books from the bar opens that one alone, still windowed, and the Studio loads no
    // more chapters for it.
    for (const bookNum of [3, 4]) {
      const box = (await page.getByTestId(`split-segment-${bookNum}`).boundingBox())!;
      await page.mouse.click(box.x + box.width / 2, box.y + box.height - 4);
      await expect(
        dialog.getByTestId(`split-book-${bookNum}`).locator('button[aria-expanded]'),
      ).toHaveAttribute('aria-expanded', 'true');
      await expect(openBooks).toHaveCount(1);
      await expectWindowed(`book ${bookNum} open`);
      expect(await loadedChapters()).toBe(loadedBefore);
    }

    // Dense maps still identify their target before activation. Selecting a distant book
    // must reveal its first chapter, even if its header could fit at the very bottom.
    await target.fill('96');
    await target.blur();
    await expect(suggest).toBeEnabled({ timeout: 60_000 });
    await suggest.click();
    const bar = dialog.getByTestId('split-volume-bar');
    await expect(bar).toHaveAttribute('data-overview', '');
    await expect(bar).not.toHaveAttribute('aria-busy', 'true', { timeout: 60_000 });
    const segment = (n: number) => bar.getByTestId(`split-segment-${n}`);
    const readout = bar.getByTestId('split-bar-readout');
    const expectAtTop = async (n: number) => {
      const header = dialog.getByTestId(`split-book-${n}`);
      await expect(header.locator('button[aria-expanded]')).toHaveAttribute('aria-expanded', 'true');
      await expect(segment(n)).toHaveAttribute('aria-current', 'true');
      await expect.poll(() => header.evaluate((row) => {
        const list = row.closest('[role="grid"]')!.getBoundingClientRect();
        return Math.abs(row.getBoundingClientRect().top - list.top);
      })).toBeLessThanOrEqual(1);
      await expect(dialog.locator('[data-testid^="split-node-"]').first()).toBeInViewport({ ratio: 1 });
      await expectWindowed(`book ${n} selected`);
    };
    await segment(30).hover();
    await expect(readout).toHaveText(/Book 30 · \d+ ch · ~\d+ pp/);
    await segment(30).click();
    await expectAtTop(30);
    await segment(30).press('ArrowLeft');
    await expect(segment(29)).toBeFocused();
    await expect(readout).toContainText('Book 29');
    await segment(29).press('Enter');
    await expectAtTop(29);
    await page.keyboard.press('Home');
    await page.keyboard.press('Space');
    await expectAtTop(1);
    await page.setViewportSize({ width: 390, height: 844 });
    await segment(30).click();
    await expectAtTop(30);
    await expect(readout).toContainText('Book 30');
    await expect.poll(() => bar.evaluate((el) => {
      const marks = Array.from(el.querySelectorAll('[class*="sugDiamondFilled"]'), (mark) =>
        mark.getBoundingClientRect(),
      );
      return marks.length > 1 && marks.every((mark, i) => i === 0 || marks[i - 1].right < mark.left);
    })).toBe(true);
    const unused = await dialog.getByTestId('split-chapters-list').evaluate((list) => {
      const scroll = list.closest('[data-q-slot="options-scroll"]')!;
      return scroll.getBoundingClientRect().bottom - list.getBoundingClientRect().bottom
        - parseFloat(getComputedStyle(scroll).paddingBottom);
    });
    expect(unused).toBeLessThanOrEqual(1);
    await expectCleanAudit(page, 'dense book map');
    await page.setViewportSize({ width: 1366, height: 768 });

    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await dialog.getByTestId('dialog-dirty-discard').click();
    await expect(dialog).toBeHidden();
    expect(await loadedChapters()).toBe(loadedBefore);
  });

  test('Split into Books disables Suggest after a failed dry run and recovers cleanly on the next target', async ({
    page,
  }) => {
    // One-shot failure hook for the Browser WASM worker's `auto_split_books` dry run.
    await page.addInitScript(() => {
      const state = window as unknown as {
        __quireFailNextSplitSuggest?: boolean;
        __quireFailedSplitSuggestId?: unknown;
      };
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
        const msg = args[0] as {
          id?: unknown;
          method?: unknown;
          args?: Array<{ set_physical_splits?: { auto?: { dry_run?: boolean } } }>;
        } | null;
        if (
          state.__quireFailNextSplitSuggest &&
          msg?.method === 'command' &&
          msg.args?.[0]?.set_physical_splits?.auto?.dry_run === true
        ) {
          state.__quireFailNextSplitSuggest = false;
          state.__quireFailedSplitSuggestId = msg.id;
        }
        return post.apply(this, args as Parameters<Worker['postMessage']>);
      };
      const desc = Object.getOwnPropertyDescriptor(Worker.prototype, 'onmessage')!;
      Object.defineProperty(Worker.prototype, 'onmessage', {
        configurable: true,
        get() {
          return desc.get!.call(this);
        },
        set(handler: ((this: Worker, ev: MessageEvent) => unknown) | null) {
          const wrapped =
            typeof handler === 'function'
              ? function (this: Worker, ev: MessageEvent) {
                  const data = ev.data as { id?: unknown } | null;
                  if (
                    state.__quireFailedSplitSuggestId !== undefined &&
                    data &&
                    typeof data === 'object' &&
                    data.id === state.__quireFailedSplitSuggestId
                  ) {
                    state.__quireFailedSplitSuggestId = undefined;
                    return handler.call(
                      this,
                      new MessageEvent('message', {
                        data: {
                          id: data.id,
                          ok: false,
                          error: 'Simulated split preview failure',
                          errorCode: 'internal',
                        },
                      }),
                    );
                  }
                  return handler.call(this, ev);
                }
              : handler;
          desc.set!.call(this, wrapped);
        },
      });
    });

    // Matching one-shot failure hook for Local Native's HTTP MCP `auto_split_books` dry run.
    let failNextHttpSuggest = false;
    await page.route('**/mcp', async (route) => {
      if (failNextHttpSuggest && route.request().method() === 'POST') {
        try {
          const body = JSON.parse(route.request().postData() ?? '{}') as {
            id?: unknown;
            method?: string;
            params?: { name?: string; arguments?: { dry_run?: boolean } };
          };
          if (
            body.method === 'tools/call' &&
            body.params?.name === 'auto_split_books' &&
            body.params?.arguments?.dry_run === true
          ) {
            failNextHttpSuggest = false;
            await route.fulfill({
              status: 200,
              contentType: 'application/json',
              body: JSON.stringify({
                jsonrpc: '2.0',
                id: body.id ?? null,
                result: {
                  isError: true,
                  content: [{ type: 'text', text: 'Simulated split preview failure' }],
                },
              }),
            });
            return;
          }
        } catch {
          // Fall through to the real endpoint on non-JSON payloads.
        }
      }
      await route.continue();
    });

    await openStudio(page, { width: 1366, height: 860 });
    const title = 'Split Recovery Study';
    await importEpubFromWelcome(
      page,
      'split-recovery.epub',
      buildSampleEpub({ title, chapters: 160, paragraphsPerChapter: 2 }),
      title,
    );

    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-split-books').click();
    const dialog = page.getByTestId('split-books-dialog');
    await expect(dialog).toBeVisible();

    const target = dialog.getByTestId('split-target-pages');
    const suggest = dialog.getByTestId('split-suggest');
    const summary = dialog.getByTestId('split-suggestion-summary');

    // First dry run settles with a valid multi-book suggestion.
    await target.fill('96');
    await target.blur();
    await expect(suggest).toBeEnabled({ timeout: 30_000 });
    await expect(summary).toBeVisible();

    // Fail the next dry run: the stale suggestion must clear, Suggest must disable without
    // staying busy, and the inline error must surface cleanly.
    failNextHttpSuggest = true;
    await page.evaluate(() => {
      (window as unknown as { __quireFailNextSplitSuggest?: boolean }).__quireFailNextSplitSuggest =
        true;
    });
    await target.fill('48');
    await target.blur();

    await expect(dialog.getByTestId('splits-preview-error')).toBeVisible({ timeout: 20_000 });
    await expect(suggest).toBeDisabled();
    await expect(suggest).not.toHaveAttribute('aria-busy', 'true');
    await expect(summary).toHaveCount(0);

    // Changing the target again runs a fresh dry run that clears the error and re-enables Suggest.
    await target.fill('64');
    await target.blur();
    await expect(dialog.getByTestId('splits-preview-error')).toHaveCount(0, { timeout: 20_000 });
    await expect(summary).toBeVisible({ timeout: 20_000 });
    await expect(suggest).toBeEnabled();

    const suggestedBooks = Number((await summary.textContent())?.match(/^(\d+) books?/)?.[1]);
    expect(suggestedBooks).toBeGreaterThan(1);
    await suggest.click();
    await expect(dialog.getByTestId('splits-summary')).toContainText(`${suggestedBooks} books`);

    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await dialog.getByTestId('dialog-dirty-discard').click();
    await expect(dialog).toBeHidden();
  });
});

test('Split into Books keeps actions in the list and gives Enter to the focused control', async ({
  page,
}) => {
  await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
  await openStudio(page, { width: 760, height: 700 });
  await importEpubFromWelcome(page, 'bounds.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-split-books').click();
  const list = page.getByTestId('split-chapters-list');
  const first = list.getByTestId('split-book-1');
  const toggle = first.locator('button[aria-expanded]');
  await first.focus();
  await page.keyboard.press('ArrowRight');
  await expect(toggle).toBeFocused();
  for (const expanded of ['false', 'true']) {
    await page.keyboard.press('Enter');
    await expect(toggle).toHaveAttribute('aria-expanded', expanded);
  }
  await list.locator('[data-testid^="split-here-"]').nth(1).click();
  const merge = list.getByTestId('split-merge-2');
  await expect(merge).toBeVisible();
  // This short book mounts every row, so its virtual and rendered heights must agree exactly.
  for (const width of [760, 390, 1024, 1366]) {
    await page.setViewportSize({ width, height: 768 });
    await expect(merge).toBeVisible();
    await expect.poll(() => list.evaluate((el) => {
      const rows = [...el.querySelectorAll<HTMLElement>('[role="row"]')];
      const height = rows.reduce((sum, row) => sum + row.offsetHeight, 0);
      return {
        overflow: el.scrollWidth - el.clientWidth,
        heightDrift: height - el.firstElementChild!.clientHeight,
      };
    })).toEqual({ overflow: 0, heightDrift: 0 });
  }
  await merge.press('Enter');
  await expect(list.getByTestId('split-book-2')).toHaveCount(0);
  await expect(first).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(first.getByRole('textbox').first()).toBeFocused();
});

test('Split into Books keeps one Tab stop in its grid through a scroll and keeps focus on a handle when one is deleted', async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await openStudio(page, { width: 1366, height: 768 });
  const title = 'Tab Stops';
  await importEpubFromWelcome(
    page,
    'tab-stops.epub',
    buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 2 }),
    title,
  );
  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-split-books').click();
  const dialog = page.getByTestId('split-books-dialog');
  await expect(page.getByTestId('splits-summary')).toContainText('240 ch', { timeout: 30_000 });
  const list = dialog.getByTestId('split-chapters-list');
  const tabStops = () =>
    list.evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>('button, input, [tabindex]')]
        .filter((node) => node.tabIndex >= 0)
        .map((node) => node.dataset.testid),
    );

  // One Tab stop, the focused row, even after a wheel scroll takes that row far out of view.
  const rowId = (await list.locator('[data-testid^="split-node-"]').first().getAttribute('data-testid'))!;
  const row = list.getByTestId(rowId);
  await row.focus();
  expect(await tabStops()).toEqual([rowId]);
  await list.hover();
  await page.mouse.wheel(0, 4000);
  await expect.poll(() => list.evaluate((el) => el.scrollTop)).toBeGreaterThan(2000);
  await expect(row).not.toBeInViewport();
  await expect(row).toBeFocused();
  expect(await tabStops()).toEqual([rowId]);
  await page.keyboard.press('Shift+Tab');
  await expect(row).not.toBeFocused();
  await page.keyboard.press('Tab');
  await expect(row).toBeFocused();

  // A grid whose rows hold only cells and say where they sit in the whole list; the page
  // estimate is text with a tip, not a button.
  expect(
    await list.evaluate((grid) => {
      const rows = [...grid.querySelectorAll<HTMLElement>('[role="row"]')];
      return {
        rowCount: grid.getAttribute('aria-rowcount'),
        onlyCells: rows.every((r) => [...r.children].every((c) => c.getAttribute('role') === 'gridcell')),
        indexed: rows.every((r) => Number(r.getAttribute('aria-rowindex')) === Number(r.dataset.rowIndex) + 1),
      };
    }),
  ).toEqual({ rowCount: '241', onlyCells: true, indexed: true });
  const estimate = list.getByTestId('split-book-1').getByText(/pp/).first();
  await expect(estimate).toHaveAttribute('data-q-tip', /.+/);
  await expect(list.getByTestId('split-book-1').getByRole('button', { name: /pp/ })).toHaveCount(0);

  // Deleting a handle moves focus to the handle now in its place, else the one before it; the
  // last handle hands focus to the merged book's header.
  const target = dialog.getByTestId('split-target-pages');
  await target.fill('48');
  await target.blur();
  const suggest = page.getByTestId('split-suggest');
  await expect(suggest).toBeEnabled({ timeout: 30_000 });
  await suggest.click();
  await expect(page.getByTestId('split-segment-3')).toBeVisible();
  const handles = dialog.getByRole('slider');
  let count = await handles.count();
  expect(count).toBeGreaterThanOrEqual(3);
  await handles.first().press('Delete');
  await expect(handles).toHaveCount(count - 1);
  await expect(handles.first()).toBeFocused();
  await handles.last().press('Delete');
  await expect(handles).toHaveCount(count - 2);
  await expect(handles.last()).toBeFocused();
  for (count -= 2; count > 1; count -= 1) {
    await page.keyboard.press('Delete');
    await expect(handles).toHaveCount(count - 1);
    await expect(handles.last()).toBeFocused();
  }
  await page.keyboard.press('Delete');
  await expect(handles).toHaveCount(0);
  await expect(list.getByTestId('split-book-1')).toBeFocused();
  expect(await tabStops()).toEqual(['split-book-1']);
});

test.describe('Chapter actions on the paper and its navigator', () => {
  const TITLE = 'Seams and Menus';

  async function openSeamsBook(page: Page) {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(
      page,
      'seams.epub',
      buildSampleEpub({ title: TITLE, chapters: 4, paragraphsPerChapter: 3 }),
      TITLE,
    );
    await page.getByTestId('tree-node-1').click();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    return (name: string) => page.getByTestId(name);
  }

  const draftCount = (page: Page) =>
    page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount);

  /** Waits out a print inclusion write: a second write to the same chapter waits for the first. */
  const settled = (page: Page) =>
    expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '');

  test('a row Section Menu acts on its own chapter, and its print items agree with the row checkbox', async ({
    page,
  }) => {
    const id = await openSeamsBook(page);
    await expect(id('tree-node-1')).toHaveAttribute('aria-selected', 'true');

    // Every row keeps the row height the virtual tree places rows by, Section Menu included.
    const rowHeights = await id('literary-tree').evaluate((tree) => {
      const token = Number.parseFloat(getComputedStyle(tree).getPropertyValue('--q-tree-row-h'));
      return [...tree.querySelectorAll('[role="treeitem"]')].map((row) => row.getBoundingClientRect().height - token);
    });
    expect(rowHeights).toEqual([0, 0, 0, 0]);

    // Edit Section from the menu of a row that is not selected edits that row's chapter.
    await chooseSectionAction(page, 3, 'edit');
    const rename = id('rename-node-dialog');
    await expect(rename).toBeVisible();
    await expect(id('rename-node-title')).toHaveValue('Chapter 3: Folio 3');
    await page.keyboard.press('Escape');
    await expect(rename).toBeHidden();
    await expect(id('tree-node-1')).toHaveAttribute('aria-selected', 'true');

    // Exclude and Include in the menu flip the state the row checkbox shows, and the checkbox
    // still toggles print inclusion by itself.
    const toggle = id('toggle-exclude-3');
    await expect(toggle).toHaveAttribute('aria-checked', 'true');
    await chooseSectionAction(page, 3, 'exclude');
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await expect(id('excluded-badge-3')).toBeVisible();
    await settled(page);
    await chooseSectionAction(page, 3, 'include');
    await expect(toggle).toHaveAttribute('aria-checked', 'true');
    await settled(page);
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await settled(page);
    await id('section-menu-3').click();
    await expect(id('section-menu-include-3')).toBeVisible();
    await expect(id('section-menu-exclude-3')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(id('section-menu-include-3')).toHaveCount(0);
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-checked', 'true');
    await expect(id('tree-node-1')).toHaveAttribute('aria-selected', 'true');
  });

  test('the paper shows each neighbor at its seams, opens it, and merges up only without text drafts', async ({
    page,
  }) => {
    const id = await openSeamsBook(page);
    const slip = id('title-slip');
    const rows = page.locator('[data-testid^="tree-node-"]');
    await expect(rows).toHaveCount(4);

    // The first chapter has nothing above it.
    await expect(slip).toContainText('Chapter 1: Folio 1');
    await expect(id('seam-top')).toHaveCount(0);
    await expect(id('seam-bottom')).toHaveAttribute('data-seam-kind', 'chapter');

    // Chapter 2 shows the end of Chapter 1 above its seam; pressing that fringe opens Chapter 1.
    await id('tree-node-2').click();
    await expect(slip).toContainText('Chapter 2: Folio 2');
    await expect(id('seam-top')).toHaveAttribute('data-seam-kind', 'chapter');
    const fringe = id('seam-top-fringe');
    await expect(fringe).toContainText('every spread opened flat.');
    await fringe.click();
    await expect(id('tree-node-1')).toHaveAttribute('aria-selected', 'true');
    await expect(slip).toContainText('Chapter 1: Folio 1');

    // Open on the bottom seam of Chapter 2 opens Chapter 3.
    await id('tree-node-2').click();
    await id('seam-open-next').click();
    await expect(id('tree-node-3')).toHaveAttribute('aria-selected', 'true');
    await expect(slip).toContainText('Chapter 3: Folio 3');

    // A text draft holds Merge Up until it is saved.
    const mergeUp = id('seam-merge-up');
    await expect(mergeUp).toBeEnabled();
    await id('block-prose-3-0').click();
    await id('block-editor-3-0').fill('A drafted paragraph before the merge.');
    await expect.poll(() => draftCount(page)).toBe(1);
    await expect(mergeUp).toBeDisabled();
    await id('save-block-3-0').click();
    await expect.poll(() => draftCount(page)).toBe(0);
    await expect(mergeUp).toBeEnabled();

    // Merge Up joins Chapter 3 to Chapter 2; Undo brings the four chapters back.
    await mergeUp.click();
    await expect(rows).toHaveCount(3);
    await expect(id('tree-node-3')).toHaveCount(0);
    await id('btn-undo').click();
    await expect(rows).toHaveCount(4);
    await expect(id('tree-node-3')).toBeVisible();
  });

  test('the title slip renames in place, cancels on Escape, and switches print inclusion with the row checkbox', async ({
    page,
  }) => {
    const id = await openSeamsBook(page);
    await id('tree-node-2').click();
    const slipTitle = id('slip-title');
    const field = id('slip-title-input');
    await expect(slipTitle).toContainText('Chapter 2: Folio 2');

    // Escape leaves the title as it was.
    await slipTitle.click();
    await expect(field).toBeFocused();
    await expect(field).toHaveValue('Chapter 2: Folio 2');
    await field.fill('Discarded Title');
    await field.press('Escape');
    await expect(field).toHaveCount(0);
    await expect(slipTitle).toBeFocused();
    await expect(slipTitle).toContainText('Chapter 2: Folio 2');
    await expect(id('tree-node-2')).toContainText('Chapter 2: Folio 2');

    // Enter renames the chapter, and the navigator row follows.
    await slipTitle.click();
    await field.fill('The Second Gathering');
    await field.press('Enter');
    await expect(field).toHaveCount(0);
    await expect(slipTitle).toContainText('The Second Gathering');
    await expect(id('tree-node-2')).toContainText('The Second Gathering');

    // In Print and the row checkbox show and change one state.
    const inPrint = id('slip-in-print');
    const toggle = id('toggle-exclude-2');
    await expect(inPrint).toHaveAttribute('aria-checked', 'true');
    await inPrint.click();
    await expect(toggle).toHaveAttribute('aria-checked', 'false');
    await expect(inPrint).toHaveAttribute('aria-checked', 'false');
    await settled(page);
    await toggle.click();
    await expect(inPrint).toHaveAttribute('aria-checked', 'true');
    await expect(toggle).toHaveAttribute('aria-checked', 'true');
  });
});
