import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf } from './fixtures';
import {
  chooseExport,
  chooseSectionAction,
  dismissVisibleNotices,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openOptionsSection,
  openPagePaper,
  openSignatures,
  openStudio,
  openTab,
  readDownloadBuffer,
  revealTreeRow,
  settleEdit,
  showSignaturesView,
  startTutorialFromWelcome,
  TUTORIAL_STEP_COUNT,
} from './helpers';

const SAMPLE_EPUB = buildSampleEpub({ title: 'The Close Book Test', chapters: 4, paragraphsPerChapter: 10 });

// More than the 200-node tree window, so the sidebar must load the full tree for later books.
const MANY_CHAPTERS_EPUB = buildSampleEpub({
  title: 'Two Hundred Thirty Chapters',
  chapters: 230,
  paragraphsPerChapter: 2,
});

const RIBBON_BOOK_TABS = ['manuscript', 'design', 'print'] as const;

/** Disabled because a run would change nothing, and saying so in its tip. */
async function expectUpToDate(button: Locator) {
  await expect(button).toHaveAttribute('data-q-tip', 'Up to date', { timeout: 40_000 });
  await expect(button).toBeDisabled();
}

/** Every `auditLayout()` finding list is empty once the import toast has gone. */
async function expectCleanAudit(page: Page, where: string) {
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const a = window.__quireAgent.auditLayout();
          return {
            clipped: a.clippedControls,
            overflows: a.horizontalOverflows,
            belowFold: a.belowFoldControls,
            contrast: a.contrastIssues,
            disabledParity: a.disabledParityIssues,
            overlapping: a.overlappingControls,
            overlays: a.overlayOverlaps,
            occluded: a.occludedControls,
            errors: a.runtimeErrors,
          };
        }),
      { message: where },
    )
    .toEqual({
      clipped: [],
      overflows: [],
      belowFold: [],
      contrast: [],
      disabledParity: [],
      overlapping: [],
      overlays: [],
      occluded: [],
      errors: [],
    });
}

test.describe('Close Book, ribbon/canvas coupling, Sheets impose card & Physical Book folders', () => {
  test('the Ribbon exists only with a book; Close Book returns to the empty shell with and without unsaved changes', async ({
    page,
  }, testInfo) => {
    await openStudio(page, { width: 1366, height: 860 });

    // Before import the empty shell has no Ribbon at all.
    await expect(page.getByTestId('ribbon-tab-file')).toHaveCount(0);
    for (const tab of RIBBON_BOOK_TABS) {
      await expect(page.getByTestId(`ribbon-tab-${tab}`)).toHaveCount(0);
    }
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);

    // No unsaved changes: the File tab's Close Book closes at once.
    await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    for (const tab of RIBBON_BOOK_TABS) {
      await expect(page.getByTestId(`ribbon-tab-${tab}`)).toBeEnabled();
    }
    await openTab(page, 'file');
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('replace-book-confirm')).toHaveCount(0);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('project-title')).toHaveCount(0);
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);
    await expect(page.getByTestId('ribbon-tab-file')).toHaveCount(0);

    // Browser Storage keeps even a book closed immediately after import.
    const native = testInfo.project.name === 'local-native';
    const card = page.locator('[data-testid^="welcome-shelf-open-"]', { hasText: 'The Close Book Test' });
    if (native) await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    else await card.click();
    await page.getByTestId('view-mode-edit').click();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    const corrected = (await firstBlock.inputValue()).replace('teh', 'the');
    await firstBlock.fill(corrected);
    await page.locator('[data-testid^="save-block-"]').first().click();
    // Home in the browser can arrive while Save is still writing the block.
    if (native) {
      await expect(page.getByTestId('btn-undo')).toBeEnabled();
      // The browser can block the download or the user can cancel the save prompt.
      await page.evaluate(() => {
        const blockArchive = (event: MouseEvent) => {
          if (!(event.target instanceof HTMLAnchorElement) || !event.target.download.endsWith('.quire')) return;
          event.preventDefault();
          document.removeEventListener('click', blockArchive, true);
          document.body.dataset.blockedArchive = event.target.download;
        };
        document.addEventListener('click', blockArchive, true);
      });
      await (await chooseExport(page, 'quire')).click();
      await expect(page.locator('body')).toHaveAttribute('data-blocked-archive', /\.quire$/);
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-busy', '');
    }
    await page.getByTestId('btn-close-book-home').click();
    if (native) {
      const confirm = page.getByTestId('replace-book-confirm');
      await expect(confirm).toBeVisible();
      await expect(confirm).toContainText('Close current book?');
      await confirm.getByRole('button', { name: 'Cancel' }).click();
      await expect(confirm).toBeHidden();
      await expect(page.getByTestId('project-title')).toHaveText('The Close Book Test');

      await page.getByTestId('btn-close-book-home').click();
      await page.getByTestId('confirm-close-book').click();
    }
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('project-title')).toHaveCount(0);
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);
    await expect(page.getByTestId('ribbon-tab-file')).toHaveCount(0);
    if (!native) {
      await card.click();
      await page.getByTestId('view-mode-edit').click();
      await page.locator('[data-testid^="block-prose-"]').first().click();
      await expect(firstBlock).toHaveValue(corrected);
    }
  });

  test('ribbon tabs and the canvas view switcher drive each other, and Sheets waits on the impose card', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'coupling.epub', SAMPLE_EPUB, 'The Close Book Test');
    const studio = page.locator('[data-quire-studio]');

    // Ribbon -> canvas
    await openTab(page, 'manuscript');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'edit');
    await openTab(page, 'design');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await openTab(page, 'print');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'imposed');

    // Sheets shows the impose card first; changing a setting there does not impose behind it.
    const card = page.getByTestId('imposed-empty-stage');
    await expect(card).toBeVisible();
    await settleEdit(page, 'The Close Book Test', () =>
      page.getByTestId('select-flip-edge').getByRole('radio', { name: 'Short edge' }).click(),
    );
    await expect(card).toBeVisible();
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);
    await expect(studio).not.toHaveAttribute('data-quire-compile-state', 'imposing');

    // Each tab has one view; File leaves the view as it was.
    await openTab(page, 'manuscript');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'edit');
    await openTab(page, 'file');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'edit');

    // Canvas switcher -> ribbon
    await page.getByTestId('view-mode-imposed').click();
    await expect(page.getByTestId('ribbon-tab-print')).toHaveAttribute('aria-selected', 'true');
    await expect(card).toBeVisible();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('ribbon-tab-manuscript')).toHaveAttribute('aria-selected', 'true');
    await page.getByTestId('view-mode-imposed').click();
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('ribbon-tab-design')).toHaveAttribute('aria-selected', 'true');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');

    // Only the explicit action imposes.
    await page.getByTestId('view-mode-imposed').click();
    await page.getByTestId('btn-impose-from-canvas').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(card).toHaveCount(0);

    // Ribbon buttons stay ellipsis-free across every tab.
    for (const tab of ['file', ...RIBBON_BOOK_TABS] as const) {
      await page.getByTestId(`ribbon-tab-${tab}`).click();
      const panel = page.getByTestId(`ribbon-panel-${tab}`);
      await expect(panel).toBeVisible();
      const labels = await panel
        .locator('button:not([role="combobox"]):not([aria-haspopup="listbox"])')
        .evaluateAll((els) =>
          els.map((el) => (el as HTMLElement).innerText.trim()).filter((text) => text.length > 0),
        );
      expect(labels.length, `ribbon-panel-${tab} has labelled buttons`).toBeGreaterThan(0);
      expect(
        labels.filter((text) => text.endsWith('…') || text.endsWith('...')),
        `ribbon-panel-${tab}`,
      ).toEqual([]);
    }
  });

  test('the navigator keeps [ Chapters | Books ] across views with context metadata and collapsible Signatures in Sheets', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    const title = 'Navigator by View';
    await importEpubFromWelcome(
      page,
      'navigator.epub',
      buildSampleEpub({ title, chapters: 6, paragraphsPerChapter: 18 }),
      title,
    );
    const id = (name: string) => page.getByTestId(name);
    const pane = id('left-pane');
    const paneWidth = async () => (await pane.boundingBox())!.width;
    await id('view-mode-edit').click();
    await expect(id('literary-tree')).toBeVisible();
    await expect(id('left-tab-literary')).toHaveText('Chapters');
    await expect(id('left-tab-physical')).toHaveText('Books');
    const textWidth = await paneWidth();

    // Spread numbers a chapter row by the page it starts on once the book is compiled.
    await id('view-mode-spread').click();
    await id('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(60_000));
    expect(compiled.compileState).toBe('ready');
    await expect(id('tree-node-2')).toContainText(/p\. \d+/);
    await expect(id('left-pane-signatures')).toHaveCount(0);
    expect(await paneWidth()).toBe(textWidth);

    // Switching back to Manuscript immediately updates chapter rows back to word counts.
    await id('ribbon-tab-manuscript').click();
    await expect(id('tree-node-2')).not.toContainText(/p\. \d+/);
    await expect(id('tree-node-2')).toContainText(/\d+/);
    expect(await paneWidth()).toBe(textWidth);

    // Sheets keeps [ Chapters | Books ], shows Sig. N on chapter rows, and exposes collapsible Signatures (N).
    await id('view-mode-imposed').click();
    await id('btn-impose-from-canvas').click();
    await expect(id('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(id('left-pane-switch')).toBeVisible();
    await expect(id('left-tab-literary')).toHaveText('Chapters');
    await expect(id('left-tab-physical')).toHaveText('Books');
    await expect(id('literary-tree')).toBeVisible();
    await expect(id('tree-node-2')).toContainText(/Sig\. \d+/);
    await expect(id('tree-node-6')).toContainText(/Sig\. \d+/);

    const sigToggle = id('left-pane-signatures-toggle');
    const signatures = id('left-pane-signatures');
    await expect(sigToggle).toHaveAttribute('aria-expanded', 'true');
    await expect(signatures).toBeVisible();
    await expect(id('sig-jump-1')).toBeVisible();
    const sigCount = await signatures.locator('[data-testid^="sig-jump-"]').count();
    expect(sigCount).toBeGreaterThan(1);
    await id(`sig-jump-${sigCount}`).click();
    await expect(id('imposed-toolbar')).toContainText(`Sig ${sigCount}`);
    await expect(id(`sig-jump-${sigCount}`)).toHaveAttribute('aria-current', 'true');

    // Clicking a chapter in Sheets jumps directly to the imposed sheet containing its start page.
    await id('tree-node-2').click();
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await id('tree-node-6').click();
    await expect(id('imposed-sheet-stage')).toBeVisible();
    const sigText6 = (await id('tree-node-6').textContent()) ?? '';
    const expectedSig6 = /Sig\. (\d+)/.exec(sigText6)?.[1];
    expect(expectedSig6).toBeTruthy();
    await expect(id('imposed-toolbar')).toContainText(`Sig ${expectedSig6}`);

    // Collapsing and reopening Signatures (N) works cleanly with zero layout issues.
    await sigToggle.click();
    await expect(sigToggle).toHaveAttribute('aria-expanded', 'false');
    await expect(signatures).toBeHidden();
    await sigToggle.click();
    await expect(sigToggle).toHaveAttribute('aria-expanded', 'true');
    await expect(signatures).toBeVisible();
    expect(await paneWidth()).toBe(textWidth);

    // Text shows word counts again, where a second book starts from a row's Section Menu.
    await id('view-mode-edit').click();
    await expect(id('literary-tree')).toBeVisible();
    await expect(signatures).toHaveCount(0);
    await expect(id('tree-node-2')).not.toContainText(/Sig\.|p\./);
    expect(await paneWidth()).toBe(textWidth);
    await chooseSectionAction(page, 4, 'startBook');
    await expect(id('book-folder-2')).toBeVisible();

    // With two books, Sheets still keeps [ Chapters | Books ], shows folders + collapsible Signatures,
    // and clicking a chapter in another book switches to that book cleanly.
    await id('view-mode-imposed').click();
    await expect(id('left-tab-literary')).toHaveText('Chapters');
    await expect(id('left-tab-literary')).toHaveAttribute('aria-checked', 'true');
    await expect(id('book-folder-1')).toBeVisible();
    await expect(id('book-folder-2')).toBeVisible();
    await expect(signatures).toBeVisible();
    await id('left-tab-physical').click();
    await expect(id('physical-books-list')).toBeVisible();
    await expect(id('volume-card-2')).toBeVisible();
    await expect(signatures).toHaveCount(0);
    await id('left-tab-literary').click();
    await expect(signatures).toBeVisible();
    expect(await paneWidth()).toBe(textWidth);

    await id('view-mode-edit').click();
    await expect(id('left-tab-literary')).toHaveText('Chapters');
    await expect(id('literary-tree')).toBeVisible();
    expect(await paneWidth()).toBe(textWidth);
  });

  test('ribbon accents stay fixed through compile and impose, and Impose fields carry no titles', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    const studio = page.locator('[data-quire-studio]');
    const compile = page.getByTestId('ribbon-compile-book');
    const imposeSheets = page.getByTestId('ribbon-impose-view');
    const download = page.getByTestId('ribbon-impose-download');

    // Typeset Full Book and Print Sheets PDF are the accent commands, before and after they run.
    await openTab(page, 'design');
    await expect(compile).toHaveAttribute('data-q-variant', 'ribbonPrimary');
    await compile.click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(compile).toHaveAttribute('data-q-variant', 'ribbonPrimary');

    await openTab(page, 'print');
    const panel = page.getByTestId('ribbon-panel-print');
    // Ribbon fields carry no title above them; they keep their accessible names.
    await expect(panel.locator('[data-slot="select-label"]')).toHaveCount(0);
    await expect(panel.getByRole('combobox', { name: 'Sheet size', exact: true })).toBeVisible();
    await expect(panel.getByRole('combobox', { name: 'Fold', exact: true })).toBeVisible();
    // Sheets per signature has one home: the Signatures dialog.
    await expect(panel.getByTestId('input-sheets-per-sig')).toHaveCount(0);

    await expect(imposeSheets).toHaveAttribute('data-q-variant', 'ribbon');
    await expect(download).toHaveAttribute('data-q-variant', 'ribbonPrimary');
    await imposeSheets.click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(imposeSheets).toHaveAttribute('data-q-variant', 'ribbon');
    await expect(download).toHaveAttribute('data-q-variant', 'ribbonPrimary');
  });

  test('Typeset Full Book and Impose Sheets disable only while running them would change nothing; Print Sheets PDF never does', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'current.epub', SAMPLE_EPUB, 'The Close Book Test');
    const compile = page.getByTestId('ribbon-compile-book');
    const imposeSheets = page.getByTestId('ribbon-impose-view');
    const download = page.getByTestId('ribbon-impose-download');

    await openTab(page, 'design');
    await expect(compile).toBeEnabled();
    await compile.click();
    await expectUpToDate(compile);

    // Each layout change makes the compile stale, so Typeset Full Book is available again.
    const edits = [
      ['input-font-size', '12.5'],
      ['input-margin-inner-dialog', '22'],
    ] as const;
    for (const [testId, value] of edits) {
      const inPagePaper = testId.endsWith('-dialog');
      if (inPagePaper) await openPagePaper(page, 'margins');
      const field = page.getByTestId(testId);
      await field.fill(value);
      await field.press('Enter');
      if (inPagePaper) await page.getByTestId('page-paper-close').click();
      await expect(compile, testId).toBeEnabled();
      await expect(compile, testId).toHaveAttribute('data-q-tip', /./);
      await expect(compile, testId).not.toHaveAttribute('data-q-tip', 'Up to date');
      await compile.click();
      await expectUpToDate(compile);
    }

    // Before any sheets exist, Print Sheets PDF already exports the imposed book.
    await openTab(page, 'print');
    await expect(page.getByTestId('imposed-empty-stage')).toBeVisible();
    await expect(download).toBeEnabled();
    await expect(imposeSheets).toBeEnabled();
    await imposeSheets.click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expectUpToDate(imposeSheets);
    await expect(download).toBeEnabled();
    await expect(download).not.toHaveAttribute('data-q-tip', 'Up to date');
  });

  test('a portrait Quarto sheet on a wide stage shows front and back side by side and turns whole sheets', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'quarto.epub', SAMPLE_EPUB, 'The Close Book Test');
    const studio = page.locator('[data-quire-studio]');
    const toolbar = page.getByTestId('imposed-toolbar');

    await openTab(page, 'print');
    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await page.getByTestId('sheet-orientation-portrait').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expectUpToDate(page.getByTestId('ribbon-impose-view'));

    await expect(toolbar).toHaveAttribute('data-quire-sheet-sides', 'both');
    await expect(page.getByTestId('sheet-side-switch')).toHaveCount(0);
    const frames = page.locator('[data-testid^="imposed-side-"]');
    await expect(frames).toHaveCount(2);
    await expect(frames.locator('canvas')).toHaveCount(2);

    // Front left of back on one row, each with fold guides that cover exactly its own side.
    const [front, back] = [(await frames.nth(0).boundingBox())!, (await frames.nth(1).boundingBox())!];
    expect(Math.abs(front.y - back.y)).toBeLessThanOrEqual(1);
    expect(back.x).toBeGreaterThanOrEqual(front.x + front.width);
    expect(front.height).toBeGreaterThan(front.width);
    for (let i = 0; i < 2; i++) {
      const frame = (await frames.nth(i).boundingBox())!;
      const guides = (await frames.nth(i).getByTestId('sheet-fold-guides').boundingBox())!;
      expect(guides).toEqual(frame);
    }

    // Next and Previous move a whole sheet, and the pair stays on screen.
    const sheets = Number(await studio.getAttribute('data-quire-sheets'));
    expect(sheets).toBeGreaterThan(1);
    await expect(toolbar).toHaveAttribute('data-quire-sheet-index', '1');
    for (let sheet = 2; sheet <= sheets; sheet++) {
      await page.getByTestId('btn-next-sheet').click();
      await expect(toolbar).toHaveAttribute('data-quire-sheet-index', String(sheet));
      await expect(toolbar).toHaveAttribute('data-quire-sheet-sides', 'both');
      await expect(frames).toHaveCount(2);
    }
    await expect(page.getByTestId('btn-next-sheet')).toBeDisabled();
    await page.getByTestId('btn-prev-sheet').click();
    await expect(toolbar).toHaveAttribute('data-quire-sheet-index', String(sheets - 1));

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await expect(page.locator('html')).toHaveAttribute('data-theme', scheme);
      await expectCleanAudit(page, `Quarto front and back, ${scheme}`);
    }
  });

  test('selected pages keep their source numbers from the estimated map through imposition', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page);
    await importEpubFromWelcome(page, 'range.epub', SAMPLE_EPUB, 'The Close Book Test');
    const bookPages = await id('status-telemetry').getAttribute('data-quire-status-pages');
    await openSignatures(page, 'gatherings');
    await id('input-page-range').fill('7-8, 3, 5-6');
    await id('input-page-range').press('Enter');
    await expect(id('signatures-warnings')).toContainText('estimates until the book is typeset');
    await id('signatures-close').click();
    await expect(id('signatures-dialog')).toBeHidden();

    await id('ribbon-tab-design').click();
    await id('ribbon-book-pages').click();
    await expect(id('book-pages-footer-metrics')).toContainText(`~${bookPages} pp`);
    await id('book-pages-close').click();

    const expectSourceOrder = async () => {
      await showSignaturesView(page, 'map');
      const row = id('sig-dialog-row-1');
      await expect(row).toContainText('pp. 7–8, 3, 5–6');
      const slots = row.locator('[data-q-tip^="Page "]');
      for (const [index, source] of [7, 8, 3, 5, 6].entries()) {
        await expect(slots.nth(index)).toHaveAttribute('data-q-tip', `Page ${source}`);
      }
    };
    await id('view-mode-spread').click();
    await id('btn-open-test-print').click();
    await id('test-print-open-signatures-map').click();
    await expect(id('sig-dialog-estimated-badge')).toBeVisible();
    await expectSourceOrder();

    await id('sig-dialog-jump-1').click();
    await expect(id('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await id('status-open-signatures-map').click();
    await expectSourceOrder();
    await expect(id('sig-dialog-estimated-badge')).toHaveCount(0);
  });

  test('disjoint source ranges keep the whole signature, every page tip and both actions reachable', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    const pages = Array.from({ length: 46 }, (_, i) => 159 - 2 * i);
    const range = pages.join(', ');
    await openStudio(page);
    await importPdfFromWelcome(page, 'pages.pdf', buildSamplePdf({ pages: 160, title: 'Pages' }), 'Pages');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await id('select-impose-format').click();
    await page.getByRole('option', { name: /Octavo/ }).click();
    await openSignatures(page, 'gatherings');
    await id('input-page-range').fill(range);
    await id('input-page-range').press('Enter');
    await id('signatures-close').click();
    await expect(id('signatures-dialog')).toBeHidden();

    const summary = id('pdf-sig-jump-1');
    await expect(summary).toContainText(range);
    await expect(id('pdf-sig-jump-2')).toHaveCount(0);
    await expectCleanAudit(page, 'PDF sidebar with a long source range');
    await id('ribbon-signatures-map').click();
    await showSignaturesView(page, 'map');
    const row = id('sig-dialog-row-1');
    await expect(row).toContainText(range);
    await expect(row.locator('[data-q-tip^="Page "]')).toHaveCount(pages.length);
    for (const [width, height] of [[1366, 768], [1024, 768], [760, 700], [390, 844]]) {
      await page.setViewportSize({ width, height });
      await expect.poll(() => row.evaluate((element) => {
        const targets = element.querySelectorAll('span[data-q-tip], button');
        const slots = Array.from(element.querySelectorAll('span[data-q-tip]'));
        const rowSizes = new Map<number, number>();
        for (const slot of slots) {
          const y = Math.round(slot.getBoundingClientRect().top);
          rowSizes.set(y, (rowSizes.get(y) ?? 0) + 1);
        }
        if (new Set(rowSizes.values()).size !== 1 || element.scrollWidth > element.clientWidth) return false;
        return Array.from(targets).every((target) => {
          const box = target.getBoundingClientRect();
          return target.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
        });
      }), { message: `Page tips and actions at ${width}px` }).toBe(true);
    }
    await id('sig-dialog-jump-1').press('Tab');
    await expect(id('sig-dialog-download-1')).toBeFocused();
    await id('sig-dialog-jump-1').click();
    await expect(id('imposed-sheet-stage')).toBeVisible();
  });

  test('Signatures Map opens from the ribbon and from the Status Bar on Spread view; Guides hide non-printing guides', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'sigmap.epub', SAMPLE_EPUB, 'The Close Book Test');
    const sigMap = page.getByTestId('signatures-dialog');

    // Status Bar "N signatures" works from the Spread view, without imposing.
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');
    await page.getByTestId('status-open-signatures-map').click();
    await expect(sigMap).toBeVisible();
    // The Status Bar promises the signature map, so Gatherings opens on it; blank placement is
    // one section away.
    await expect(sigMap.getByTestId('options-section-gatherings')).toHaveAttribute('aria-selected', 'true');
    await expect(sigMap.getByTestId('signatures-view-map')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('sig-dialog-row-1')).toBeVisible();
    await openOptionsSection(page, 'blanks', 'signatures-dialog');
    await expect(page.getByTestId('sig-map-blank-placement')).toBeVisible();
    await sigMap.getByTestId('signatures-close').click();
    await expect(sigMap).toBeHidden();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');

    // Ribbon Signatures button on the Print tab.
    await openTab(page, 'print');
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(sigMap).toBeVisible();
    // A plain opening shows Gatherings on its folding; the map is its view tab away.
    await expect(sigMap.getByTestId('signatures-view-folding')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('sig-dialog-row-1')).toHaveCount(0);
    await showSignaturesView(page, 'map');
    // View Sheet imposes on demand and lands on the Sheets view.
    await page.getByTestId('sig-dialog-jump-1').click();
    await expect(sigMap).toBeHidden();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });

    // The Guides toggle hides the non-printing guides on the sheet and in the options schematic.
    // It is a toggle button named by its visible label.
    const guides = page.getByTestId('toggle-print-guides');
    await expect(page.getByRole('button', { name: 'Guides', exact: true })).toHaveAttribute(
      'data-testid',
      'toggle-print-guides',
    );
    await expect(guides).toHaveText('Guides');
    await expect(guides).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('sheet-fold-guides')).toHaveCount(1);
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    const canvasGuide = page.getByTestId('sheet-fold-guides').locator('line').first();
    const motion = await canvasGuide.evaluate((line) => getComputedStyle(line).animationName);
    expect(motion).not.toBe('none');
    await guides.click();
    await expect(guides).toHaveAttribute('aria-pressed', 'false');
    await expect(page.getByTestId('sheet-fold-guides')).toHaveCount(0);

    await page.getByTestId('ribbon-impose-options').click();
    const impDialog = page.getByTestId('impose-options-dialog');
    await expect(impDialog).toBeVisible();
    await page.getByTestId('impose-preview-sheet').click();
    await expect(page.getByTestId('schematic-guides')).toHaveCount(0);
    await page.getByTestId('toggle-print-guides-dialog').click();
    await expect(page.getByTestId('schematic-guides')).toHaveCount(1);
    const diagramGuide = page.getByTestId('schematic-guides').locator('line').first();
    for (const tab of ['sheet', 'duplex', 'creep-tab']) {
      await page.getByTestId(`impose-preview-${tab}`).click();
      if (tab === 'creep-tab') await page.getByTestId('impose-preview-creep-view-sheet').click();
      await expect(diagramGuide).toHaveCSS('animation-name', motion);
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await expect(diagramGuide).toHaveCSS('animation-name', 'none');
    await impDialog.getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('sheet-fold-guides')).toHaveCount(1);
    await expect(canvasGuide).toHaveCSS('animation-name', 'none');
  });

  test('more than 200 chapters: Auto-Split twice keeps folders in step with the volumes and the last book is not empty', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'many.epub', MANY_CHAPTERS_EPUB, 'Two Hundred Thirty Chapters');
    const telemetry = page.getByTestId('status-telemetry');
    const folders = page.locator('[data-testid^="book-folder-"]:not([data-testid^="book-folder-toggle-"])');

    const autoSplit = async (targetPages: string) => {
      await page.getByTestId('ribbon-split-books').click();
      await expect(page.getByTestId('split-books-dialog')).toBeVisible();
      await page.getByTestId('split-target-pages').fill(targetPages);
      await page.getByTestId('split-target-pages').blur();
      await page.getByTestId('split-suggest').click();
      await page.getByTestId('confirm-split-books').click();
      await expect(page.getByTestId('split-books-dialog')).toBeHidden({ timeout: 30_000 });
    };
    const expectLastBookHasChapters = async (moreThan: number) => {
      await expect
        .poll(async () => Number(await telemetry.getAttribute('data-quire-status-volumes')), {
          timeout: 30_000,
        })
        .toBeGreaterThan(moreThan);
      const volumes = Number(await telemetry.getAttribute('data-quire-status-volumes'));
      await expect(folders).toHaveCount(volumes);
      const toggle = page.getByTestId(`book-folder-toggle-${volumes}`);
      if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click();
      const lastTree = page.getByTestId(`book-tree-${volumes}`);
      await lastTree.evaluate((el) => el.scrollIntoView({ block: 'start' }));
      await expect(lastTree.locator('[data-testid^="tree-node-"]').first()).toBeVisible({
        timeout: 30_000,
      });
      // Its chapters are the book's final ones, loaded beyond the first 200 tree rows.
      await expect(await revealTreeRow(lastTree, 'Chapter 230')).toBeVisible();
      return volumes;
    };

    await openTab(page, 'manuscript');
    // One book: the plain chapter tree, no folders yet.
    await expect(telemetry).toHaveAttribute('data-quire-status-volumes', '1');
    await expect(folders).toHaveCount(0);
    await autoSplit('300');
    const afterFirst = await expectLastBookHasChapters(1);
    await autoSplit('150');
    await expectLastBookHasChapters(afterFirst);

    // Split into Books renders the volume bar and a windowed list that mounts only visible rows
    // (well under 100 DOM nodes for 230 chapters), with collapsible book headers.
    await page.getByTestId('ribbon-split-books').click();
    const splitsDialog = page.getByTestId('split-books-dialog');
    await expect(splitsDialog).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('split-volume-bar')).toBeVisible();
    await expect(page.getByTestId('split-book-1')).toBeVisible({ timeout: 30_000 });
    const mountedRows = splitsDialog.locator('[data-testid^="split-node-"]');
    await expect(mountedRows.first()).toBeVisible();
    expect(await mountedRows.count()).toBeLessThan(100);
    await splitsDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(splitsDialog).toBeHidden();
  });

  test('a new Part spanning two books opens, edits and prints its first included chapter', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 860 });
    const id = (name: string) => page.getByTestId(name);
    const manuscript = ['Aster', 'Bluebell', 'Clover', 'Daisy']
      .map((name, index) => `# Chapter ${index + 1}\n\n${name} in the garden.`)
      .join('\n\n');
    await id('input-import-file').setInputFiles({
      name: 'Flowers.md', mimeType: 'text/markdown', buffer: Buffer.from(manuscript),
    });
    await id('ribbon-tab-manuscript').click();
    await id('tree-node-3').click();
    await chooseSectionAction(page, 3, 'startBook');
    await expect(id('tree-vol-divider-2')).toHaveAttribute('aria-current', 'true');

    // From Book 2, group chapters 2 and 3 without clicking the new divider afterward.
    await chooseSectionAction(page, 3, 'group');
    await id('group-member-2').click();
    await id('group-kind-select').click();
    await page.getByRole('option', { name: 'Part', exact: true }).click();
    await id('group-title-input').fill('Wildflowers');
    await id('confirm-group-nodes').click();
    await expect(id('group-nodes-dialog')).toBeHidden();
    await expect(id('tree-vol-divider-1')).toHaveAttribute('aria-current', 'true');
    // The Manuscript tab shows the Text view, which reads the Part's first chapter. Spread shows
    // the Part's divider page and the action that leads on.
    await id('view-mode-spread').click();
    await expect(id('btn-divider-open-first-chapter')).toBeVisible();
    await id('view-mode-edit').click();
    await expect(id('block-prose-2-0')).toContainText('Bluebell');
    await id('block-prose-2-0').click();
    await id('block-editor-2-0').fill('Snowdrop in the garden.');
    await id('save-block-2-0').click();
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      (await chooseExport(page, 'reading_pdf')).click(),
    ]);
    expect(download.suggestedFilename()).toMatch(/-vol1-reading\.pdf$/);
    const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs');
    const loading = getDocument({ data: new Uint8Array(await readDownloadBuffer(download)) });
    try {
      const pdf = await loading.promise;
      let text = '';
      for (let i = 1; i <= pdf.numPages; i++) {
        const content = await (await pdf.getPage(i)).getTextContent();
        text += content.items.map((item) => 'str' in item ? item.str : '').join('');
      }
      expect(text).toContain('Snowdrop');
      expect(text).not.toMatch(/Bluebell|Clover/);
    } finally {
      await loading.destroy();
    }

    // The row stays selected when its first chapter moves out of print.
    await id('ribbon-tab-manuscript').click();
    await id('toggle-exclude-2').click();
    await expect(id('tree-vol-divider-2')).toHaveAttribute('aria-current', 'true');
    await expect(id('block-prose-3-0')).toContainText('Clover');
    await id('view-mode-spread').click();
    await id('book-tree-2').getByText('Wildflowers').click();
    await id('btn-divider-open-first-chapter').click();
    await expect(id('tree-node-3')).toHaveAttribute('aria-selected', 'true');
  });

  test('a Part split across books shows "(cont.)" in the next Book folder and opens there; excluded chapters gather in their own section', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'parts.epub', SAMPLE_EPUB, 'The Close Book Test');
    await openTab(page, 'manuscript');

    // Group Chapters 1-3 into "Part One" (Chapter 1 is selected after import).
    await chooseSectionAction(page, 1, 'group');
    const members = page.locator('[data-testid^="group-member-"]');
    await expect(members).toHaveCount(4);
    const chapterIds = await members.evaluateAll((els) =>
      els.map((el) => el.getAttribute('data-testid')!.replace('group-member-', '')),
    );
    await members.nth(2).click();
    await page.getByTestId('btn-fill-group-range').click();
    await page.getByTestId('group-title-input').fill('Part One');
    await page.getByTestId('confirm-group-nodes').click();
    await expect(page.getByTestId('group-nodes-dialog')).toBeHidden();
    const partTestId = await page
      .getByTestId('literary-tree')
      .locator('[data-testid^="tree-node-"]', { hasText: 'Part One' })
      .first()
      .getAttribute('data-testid');
    const partId = partTestId!.replace('tree-node-', '');

    // Start a book at Chapter 3: Book 1 = Chapters 1-2, Book 2 = Chapters 3-4, so Part One continues.
    await page.getByTestId(`tree-node-${chapterIds[2]}`).click();
    await chooseSectionAction(page, Number(chapterIds[2]), 'startBook');
    await expect(page.getByTestId('book-folder-2')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('tree-vol-divider-2')).toHaveAttribute('aria-current', 'true');
    const contRow = page.getByTestId('book-tree-2').getByTestId(`tree-node-${partId}-cont-2`);
    await expect(contRow).toBeVisible();
    await expect(contRow).toContainText('(cont.)');
    await expect(page.getByTestId('book-tree-1').getByTestId(`tree-node-${partId}`)).toBeVisible();

    // A click on a chapter in another folder changes the print target as well as the text.
    for (const [index, book] of [[1, 1], [3, 2]]) {
      await page.getByTestId(`tree-node-${chapterIds[index]}`).click();
      await expect(page.getByTestId(`tree-vol-divider-${book}`)).toHaveAttribute('aria-current', 'true');
      await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().volumeId)).toBe(book);
    }

    // Clicking the continued row opens Book 2, not the Part's start in Book 1.
    await page.getByTestId('tree-vol-divider-1').click();
    await expect(page.getByTestId('tree-vol-divider-1')).toHaveAttribute('aria-current', 'true');
    await contRow.getByText('(cont.)').click();
    await expect(page.getByTestId('tree-vol-divider-2')).toHaveAttribute('aria-current', 'true', {
      timeout: 15_000,
    });

    // Excluding a chapter moves it into "Excluded from print (1)"; including it empties the section.
    await page.getByTestId(`toggle-exclude-${chapterIds[3]}`).click();
    const excluded = page.getByTestId('excluded-section');
    await expect(excluded).toContainText('Excluded from print (1)', { timeout: 15_000 });
    await page.getByTestId('excluded-section-toggle').click();
    await page.getByTestId('excluded-tree').getByTestId(`toggle-exclude-${chapterIds[3]}`).click();
    await expect(excluded).toHaveCount(0, { timeout: 15_000 });
  });

  test('the guide offers navigation only, and a dialog opened mid-tutorial stays open beside the lit rail', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await startTutorialFromWelcome(page);
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '1', { timeout: 40_000 });
    const dock = page.getByTestId('tutorial-dock');
    // Navigation and the guide's own controls only: no button does a step's task for the learner.
    const dockButtons = () =>
      dock.locator('button').evaluateAll((els) => els.map((el) => el.getAttribute('data-testid')));
    await expect.poll(dockButtons).toEqual([
      'tutorial-step-button',
      'tutorial-expand',
      'tutorial-close',
      'tutorial-locate',
      'tutorial-prev',
      'tutorial-next',
    ]);
    await expect(page.getByTestId('tutorial-prev')).toBeDisabled();
    await expect(page.getByTestId('tutorial-prev')).toHaveText('Back');
    await expect(page.getByTestId('tutorial-next')).toHaveText('Skip step');

    // A dialog opened mid-tutorial opens beside the rail, which stays lit and usable above the
    // backdrop; the ring moves to the dialog's exit, and touching the guide never closes it.
    await page.getByTestId('btn-settings').click();
    const settings = page.getByTestId('settings-dialog');
    await expect(settings).toBeVisible();
    await expect(dock).toHaveAttribute('data-lit', '');
    await expect
      .poll(async () => {
        const rail = (await dock.boundingBox())!;
        const box = (await settings.boundingBox())!;
        return box.x + box.width <= rail.x + 1;
      }, 'settings dialog ends left of the rail')
      .toBe(true);
    const close = settings.getByRole('button', { name: 'Close' }).last();
    await expect
      .poll(async () => {
        const ring = await page.getByTestId('tutorial-ring').boundingBox();
        const target = (await close.boundingBox())!;
        return (
          ring !== null &&
          ring.x <= target.x + 1 &&
          ring.y <= target.y + 1 &&
          ring.x + ring.width >= target.x + target.width - 1 &&
          ring.y + ring.height >= target.y + target.height - 1
        );
      }, 'ring on the dialog exit')
      .toBe(true);
    await page.getByTestId('tutorial-title').click();
    await expect(settings).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '1');
    await close.click();
    await expect(settings).toBeHidden();
    await expect(dock).not.toHaveAttribute('data-lit', '');
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '1');

    // A confirmation the step did not ask for gets no ring: its primary button replaces the book.
    await page.keyboard.press('Control+k');
    await page.getByTestId('command-palette-input').fill('Tutorial');
    await page.getByTestId('palette-item-tutorial').click();
    const confirmRestart = page.getByTestId('tutorial-confirm-dialog');
    await expect(confirmRestart).toBeVisible();
    await expect(page.getByTestId('confirm-open-tutorial')).toBeVisible();
    await expect(page.getByTestId('tutorial-ring')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(confirmRestart).toHaveCount(0);
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '1');

    // Next never waits on a step; the finish card offers the shelf or the open sample.
    for (let step = 2; step <= TUTORIAL_STEP_COUNT + 1; step++) {
      await page.getByTestId('tutorial-next').click();
      await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(step));
    }
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    expect(await dockButtons()).toEqual([
      'tutorial-step-button',
      'tutorial-expand',
      'tutorial-close',
      'tutorial-finish-explore',
      'tutorial-finish-shelf',
    ]);
  });

  test('external chapter navigation auto-reveals in LeftPane and editing keeps Manuscript, Design, and Print synced', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    // 45 chapters ensure Chapter 42 sits well below the 768px LeftPane viewport and lands past Sheet 1.
    const md = Array.from({ length: 45 }, (_, i) => {
      const n = i + 1;
      const needle = n === 42 ? 'quicksilver-beacon' : 'ordinary';
      return `# Chapter ${n}\n\nParagraph one of chapter ${n} with ${needle} ink.\n\nParagraph two of chapter ${n}.\n`;
    }).join('\n');
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'forty-five.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(md, 'utf8'),
    });
    await expect(page.getByTestId('tree-node-1')).toBeVisible({ timeout: 20_000 });

    // Switch to Manuscript and jump to Chapter 42 via Ribbon Find (off-screen in LeftPane).
    await openTab(page, 'manuscript');
    const findInput = page.getByTestId('ribbon-find');
    await findInput.fill('quicksilver-beacon');
    await expect(page.getByTestId('ribbon-find-count')).toContainText('of 1', { timeout: 15_000 });
    await page.getByTestId('ribbon-find-next').click();

    // LeftPane must auto-reveal Chapter 42 cleanly inside left-pane-scroll.
    const ch42 = page.getByTestId('tree-node-42');
    await expect(ch42).toHaveAttribute('aria-selected', 'true', { timeout: 15_000 });
    await expect
      .poll(async () =>
        page.evaluate(() => {
          const pane = document.querySelector<HTMLElement>('[data-testid="left-pane-scroll"]');
          const row = document.querySelector<HTMLElement>('[data-testid="tree-node-42"]');
          if (!pane || !row) return false;
          const p = pane.getBoundingClientRect();
          const r = row.getBoundingClientRect();
          return pane.scrollTop > 200 && r.top >= p.top - 1 && r.bottom <= p.bottom + 1;
        }),
      )
      .toBe(true);

    // Edit block 0 in Chapter 42 so compile/impose must run fresh from Chapter 42.
    await page.getByTestId('edit-block-42-0').press('Enter');
    const editor = page.getByTestId('block-editor-42-0');
    await editor.fill('Revised paragraph one of chapter 42 with quicksilver-beacon ink.');
    await page.getByTestId('save-block-42-0').click();
    await expect(page.getByTestId('block-prose-42-0')).toContainText('Revised paragraph one', {
      timeout: 15_000,
    });

    // Switch Manuscript -> Print and impose fresh sheets: lands on Chapter 42's exact signature & sheet!
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-view').click();
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 45_000 });
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const imposedToolbar = page.getByTestId('imposed-toolbar');
    const landedSheetNum = Number((await imposedToolbar.getAttribute('data-quire-sheet-index')) ?? '0');
    const landedSheetSide = (await imposedToolbar.getAttribute('data-quire-sheet-side')) ?? '';
    const ch42PrintLabel = (await ch42.textContent()) ?? '';
    const ch42SigMatch = /Sig\.\s*(\d+)/.exec(ch42PrintLabel);
    expect(ch42SigMatch).not.toBeNull();
    const ch42Sig = Number(ch42SigMatch![1]);
    await expect(imposedToolbar).toContainText(`Sig ${ch42Sig}`);
    await expect(page.getByTestId(`sig-jump-${ch42Sig}`)).toHaveAttribute('aria-current', 'true');

    // Switch Print -> Design (even with lazily fetched reading PDF): lands on Chapter 42's exact spread!
    await openTab(page, 'design');
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 30_000 });
    const ch42DesignLabel = (await ch42.textContent()) ?? '';
    const ch42PageMatch = /p\.\s*(\d+)/.exec(ch42DesignLabel);
    expect(ch42PageMatch).not.toBeNull();
    const exactCh42Page = Number(ch42PageMatch![1]);
    const expectedSpreadLeft = exactCh42Page <= 1 ? 1 : exactCh42Page % 2 === 0 ? exactCh42Page : exactCh42Page - 1;
    const spreadToolbar = page.getByTestId('spread-toolbar');
    const leftPage = Number((await spreadToolbar.getAttribute('data-quire-spread-left-page')) ?? '0');
    const rightPage = Number((await spreadToolbar.getAttribute('data-quire-spread-right-page')) ?? '0');
    expect([leftPage, rightPage]).toContain(exactCh42Page);
    expect(leftPage).toBe(expectedSpreadLeft);
    expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().activeSpreadPage)).toBe(
      expectedSpreadLeft,
    );

    // Passive Design -> Print -> Design round trip keeps the exact rendered sheet, side, and spread,
    // and clicking Chapter 42 on Print confirms landedSheetNum/landedSheetSide hold exactCh42Page.
    await openTab(page, 'print');
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    expect(Number((await imposedToolbar.getAttribute('data-quire-sheet-index')) ?? '0')).toBe(
      landedSheetNum,
    );
    expect(await imposedToolbar.getAttribute('data-quire-sheet-side')).toBe(landedSheetSide);
    await expect(imposedToolbar).toContainText(`Sig ${ch42Sig}`);

    await ch42.click();
    await expect(page.getByTestId('toast-neutral')).toContainText(`p. ${exactCh42Page}`);
    await expect(page.getByTestId('toast-neutral')).toContainText(`Sheet ${landedSheetNum}`);
    expect(Number((await imposedToolbar.getAttribute('data-quire-sheet-index')) ?? '0')).toBe(
      landedSheetNum,
    );
    expect(await imposedToolbar.getAttribute('data-quire-sheet-side')).toBe(landedSheetSide);

    await openTab(page, 'design');
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 30_000 });
    expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().activeSpreadPage)).toBe(
      expectedSpreadLeft,
    );

    // Manual sidebar scroll back to top must stay put when returning to Manuscript, while preserving Chapter 42 identity.
    await page.getByTestId('left-pane-scroll').evaluate((el) => {
      el.scrollTop = 0;
    });
    await openTab(page, 'manuscript');
    await expect(page.getByTestId('block-prose-42-0')).toContainText('Revised paragraph one', {
      timeout: 15_000,
    });
    await expect(ch42).toHaveAttribute('aria-selected', 'true');
    const scrollAfter = await page.getByTestId('left-pane-scroll').evaluate((el) => el.scrollTop);
    expect(scrollAfter).toBe(0);
  });
});
