import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio } from './helpers';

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
    const decisionCard = page.getByTestId('inspector-structure-decision');
    await expect(decisionCard).toBeVisible();
    const rowValue = (label: string) =>
      decisionCard.locator('dt', { hasText: new RegExp(`^${label}$`) }).locator('~ dd');
    await expect(rowValue('Chapters')).toHaveText('4');
    await expect(rowValue('Untitled chapters')).toHaveText('2');
    await expect(rowValue('Empty subheadings removed')).toHaveText('1');
    await expectCleanAudit(page, 'inspector-light-desktop');

    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
    });
    await expectCleanAudit(page, 'inspector-dark-desktop');
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });
    await page.getByTestId('craft-inspector-close').click();

    // 3. Text view: Split Prologue at its `## Second Movement` heading block, then Undo.
    await treeNodes.nth(0).click();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();

    const headingCard = page.locator('[data-testid^="block-card-"]').filter({
      has: page.locator('[data-testid^="split-at-heading-"]'),
    }).first();
    await headingCard.hover();
    const splitBtn = headingCard.locator('[data-testid^="split-at-heading-"]');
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

    // 4. Structure ribbon: Merge untitled Chapter 2 into untitled Chapter 1, verify compile,
    //    then Undo back to 4 chapters.
    await page.getByTestId('ribbon-tab-structure').click();
    const mergeBtn = page.getByTestId('ribbon-merge-previous');
    await expect(mergeBtn).toBeVisible();

    // First chapter (Prologue) cannot merge with previous.
    await treeNodes.nth(0).click();
    await expect(mergeBtn).toBeDisabled();

    // Untitled Chapter 2 merges cleanly into Chapter 1.
    await treeNodes.nth(2).click();
    await expect(mergeBtn).toBeEnabled();
    await expectCleanAudit(page, 'structure-ribbon-merge-enabled');

    await mergeBtn.click();
    await expect(treeNodes).toHaveCount(3);
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    const afterMergeTelemetry = await page.evaluate(() =>
      window.__quireAgent.waitForCompile(30_000),
    );
    expect(afterMergeTelemetry.compileState).toBe('ready');
    expect(afterMergeTelemetry.pages).toBeGreaterThan(0);

    await page.getByTestId('btn-undo').click();
    await expect(treeNodes).toHaveCount(4);

    // 5. Matrix check across opposing extremes: Light + Dark, desktop + compact + phone,
    //    and all 5 locales on the Structure ribbon & Text view.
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
      await page.getByTestId('ribbon-tab-structure').click();
      await expect(page.getByTestId('ribbon-merge-previous')).toBeVisible();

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
    await page.getByTestId('ribbon-tab-structure').click();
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

    const target = dialog.getByTestId('split-target-pages');
    await target.fill('48');
    await target.blur();
    const suggest = page.getByTestId('split-suggest');
    await expect(suggest).toBeEnabled({ timeout: 30_000 });
    await suggest.click();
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
});
