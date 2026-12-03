import { readFile } from 'node:fs/promises';
import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { expectStill, importEpubFromWelcome, openStudio, settleEdit } from './helpers';

const SAMPLE_EPUB = buildSampleEpub({ title: 'The Close Book Test', chapters: 4, paragraphsPerChapter: 10 });

// More than the 200-node tree window, so the sidebar must load the full tree for later books.
const MANY_CHAPTERS_EPUB = buildSampleEpub({
  title: 'Two Hundred Thirty Chapters',
  chapters: 230,
  paragraphsPerChapter: 2,
});

const RIBBON_BOOK_TABS = ['structure', 'edit', 'typeset', 'impose'] as const;

test.describe('Close Book, ribbon/canvas coupling, Sheets impose card & Physical Book folders', () => {
  test('ribbon tabs need a book; Close Book returns to the welcome screen with and without unsaved changes', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });

    // Before import only File is usable.
    await expect(page.getByTestId('ribbon-tab-file')).toBeEnabled();
    for (const tab of RIBBON_BOOK_TABS) {
      await expect(page.getByTestId(`ribbon-tab-${tab}`)).toBeDisabled();
    }
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);

    // No unsaved changes: the File tab's Close Book closes at once.
    await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    for (const tab of RIBBON_BOOK_TABS) {
      await expect(page.getByTestId(`ribbon-tab-${tab}`)).toBeEnabled();
    }
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('replace-book-confirm')).toHaveCount(0);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('project-title')).not.toHaveText('The Close Book Test');
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);
    for (const tab of RIBBON_BOOK_TABS) {
      await expect(page.getByTestId(`ribbon-tab-${tab}`)).toBeDisabled();
    }

    // Unsaved changes: the Quire home button asks first; Cancel keeps the book.
    await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    await page.getByTestId('view-mode-edit').click();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    await firstBlock.fill((await firstBlock.inputValue()).replace('teh', 'the'));
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(page.getByTestId('btn-undo')).toBeEnabled();

    await page.getByTestId('btn-close-book-home').click();
    const confirm = page.getByTestId('replace-book-confirm');
    await expect(confirm).toBeVisible();
    await expect(confirm).toContainText('Close current book?');
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirm).toBeHidden();
    await expect(page.getByTestId('project-title')).toHaveText('The Close Book Test');

    await page.getByTestId('btn-close-book-home').click();
    await page.getByTestId('confirm-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('project-title')).not.toHaveText('The Close Book Test');
    await expect(page.getByTestId('btn-close-book-home')).toHaveCount(0);
    await expect(page.getByTestId('ribbon-tab-file')).toHaveAttribute('aria-selected', 'true');
  });

  test('ribbon tabs and the canvas view switcher drive each other, and Sheets waits on the impose card', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'coupling.epub', SAMPLE_EPUB, 'The Close Book Test');
    const studio = page.locator('[data-quire-studio]');

    // Ribbon -> canvas
    await page.getByTestId('ribbon-tab-edit').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'edit');
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await page.getByTestId('ribbon-tab-impose').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'imposed');

    // Sheets shows the impose card first; changing a setting there does not impose behind it.
    const card = page.getByTestId('imposed-empty-stage');
    await expect(card).toBeVisible();
    await settleEdit(page, 'The Close Book Test', () =>
      page.getByTestId('switch-collation-marks').click(),
    );
    await expect(card).toBeVisible();
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);
    await expect(studio).not.toHaveAttribute('data-quire-compile-state', 'imposing');

    await page.getByTestId('ribbon-tab-structure').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');

    // Canvas switcher -> ribbon
    await page.getByTestId('view-mode-imposed').click();
    await expect(page.getByTestId('ribbon-tab-impose')).toHaveAttribute('aria-selected', 'true');
    await expect(card).toBeVisible();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('ribbon-tab-edit')).toHaveAttribute('aria-selected', 'true');
    await page.getByTestId('view-mode-imposed').click();
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('ribbon-tab-typeset')).toHaveAttribute('aria-selected', 'true');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');

    // Only the explicit action imposes.
    await page.getByTestId('view-mode-imposed').click();
    await page.getByTestId('btn-impose-from-canvas').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(card).toHaveCount(0);

    // Ribbon commands name the action plainly: no label ends in an ellipsis.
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

  test('ribbon accents stay fixed through compile and impose, and Impose fields carry no titles', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'close.epub', SAMPLE_EPUB, 'The Close Book Test');
    const studio = page.locator('[data-quire-studio]');
    const compile = page.getByTestId('ribbon-compile-book');
    const imposeSheets = page.getByTestId('ribbon-impose-view');
    const download = page.getByTestId('ribbon-impose-download');

    // Compile Book and Download PDF are the accent commands, before and after they run.
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(compile).toHaveAttribute('data-q-variant', 'ribbonPrimary');
    await compile.click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(compile).toHaveAttribute('data-q-variant', 'ribbonPrimary');

    await page.getByTestId('ribbon-tab-impose').click();
    const panel = page.getByTestId('ribbon-panel-impose');
    // Ribbon fields carry no title above them; they keep their accessible names.
    await expect(panel.locator('[data-slot="select-label"]')).toHaveCount(0);
    await expect(panel.getByRole('combobox', { name: 'Sheet size', exact: true })).toBeVisible();
    await expect(panel.getByRole('combobox', { name: 'Fold', exact: true })).toBeVisible();
    // Sheets per signature has one home: the Impose & Sewing Options dialog.
    await expect(panel.getByTestId('input-sheets-per-sig')).toHaveCount(0);

    await expect(imposeSheets).toHaveAttribute('data-q-variant', 'ribbon');
    await expect(download).toHaveAttribute('data-q-variant', 'ribbonPrimary');
    await imposeSheets.click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(imposeSheets).toHaveAttribute('data-q-variant', 'ribbon');
    await expect(download).toHaveAttribute('data-q-variant', 'ribbonPrimary');
  });

  test('Signatures Map opens from the ribbon and from the Status Bar on Spread view; Guides hide non-printing guides', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'sigmap.epub', SAMPLE_EPUB, 'The Close Book Test');
    const sigMap = page.getByTestId('signatures-dialog');

    // Status Bar "N sigs" works from the Spread view, without imposing.
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');
    await page.getByTestId('status-open-signatures-map').click();
    await expect(sigMap).toBeVisible();
    await expect(page.getByTestId('sig-dialog-row-1')).toBeVisible();
    await expect(page.getByTestId('sig-map-blank-placement')).toBeVisible();
    await sigMap.getByRole('button', { name: 'Close' }).last().click();
    await expect(sigMap).toBeHidden();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-canvas-view', 'spread');

    // Ribbon Signatures Map button on the Impose tab.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(sigMap).toBeVisible();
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
    await impDialog.getByRole('button', { name: 'Close' }).click();
    await expect(page.getByTestId('sheet-fold-guides')).toHaveCount(1);
  });

  test('more than 200 chapters: Auto-Split twice keeps folders in step with the volumes and the last book is not empty', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'many.epub', MANY_CHAPTERS_EPUB, 'Two Hundred Thirty Chapters');
    const telemetry = page.getByTestId('status-telemetry');
    const folders = page.locator('[data-testid^="book-folder-"]:not([data-testid^="book-folder-toggle-"])');

    const autoSplit = async (targetPages: string) => {
      await page.getByTestId('ribbon-auto-split').click();
      await expect(page.getByTestId('auto-split-dialog')).toBeVisible();
      await page.getByTestId('auto-split-target-pages').fill(targetPages);
      await page.getByTestId('confirm-auto-split').click();
      await expect(page.getByTestId('auto-split-dialog')).toBeHidden({ timeout: 30_000 });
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
      await expect(lastTree.locator('[data-testid^="tree-node-"]').first()).toBeVisible({
        timeout: 30_000,
      });
      // Its chapters are the book's final ones, loaded beyond the first 200 tree rows.
      await expect(lastTree).toContainText('Chapter 230');
      return volumes;
    };

    await page.getByTestId('ribbon-tab-structure').click();
    // One book: the plain chapter tree, no folders yet.
    await expect(telemetry).toHaveAttribute('data-quire-status-volumes', '1');
    await expect(folders).toHaveCount(0);
    await autoSplit('300');
    const afterFirst = await expectLastBookHasChapters(1);
    await autoSplit('150');
    await expectLastBookHasChapters(afterFirst);

    // Edit Splits opens with only the first book expanded: only that card mounts its chapter
    // rows, and the list renders the rows in view, not all 230.
    await page.getByTestId('ribbon-explicit-splits').click();
    const splitsDialog = page.getByTestId('explicit-splits-dialog');
    await expect(page.getByTestId('split-card-1')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('split-card-toggle-0')).toHaveAttribute('aria-expanded', 'true');
    await expect(page.getByTestId('split-card-toggle-1')).toHaveAttribute('aria-expanded', 'false');
    await expect(page.getByTestId('split-picker-0')).toBeVisible();
    await expect(page.getByTestId('split-picker-1')).toHaveCount(0);
    const rowsOf = (idx: number) => splitsDialog.locator(`[data-testid^="split-node-${idx}-"]`);
    await expect(rowsOf(0).first()).toBeVisible();
    expect(await rowsOf(0).count()).toBeLessThan(100);
    await expect(rowsOf(1)).toHaveCount(0);

    // Expanding another book collapses the first and mounts only the new card's rows.
    await page.getByTestId('split-card-toggle-1').click();
    await expect(page.getByTestId('split-card-toggle-1')).toHaveAttribute('aria-expanded', 'true');
    await expect(page.getByTestId('split-card-toggle-0')).toHaveAttribute('aria-expanded', 'false');
    await expect(rowsOf(1).first()).toBeVisible();
    await expect(rowsOf(0)).toHaveCount(0);
    await splitsDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(splitsDialog).toBeHidden();
  });

  test('a Part split across books shows "(cont.)" in the next Book folder and opens there; excluded chapters gather in their own section', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'parts.epub', SAMPLE_EPUB, 'The Close Book Test');
    await page.getByTestId('ribbon-tab-structure').click();

    // Group Chapters 1-3 into "Part One" (Chapter 1 is selected after import).
    await page.getByTestId('ribbon-group-nodes').click();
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

    // Split Here at Chapter 3: Book 1 = Chapters 1-2, Book 2 = Chapters 3-4, so Part One continues.
    await page.getByTestId(`tree-node-${chapterIds[2]}`).click();
    await page.getByTestId('ribbon-split-here').click();
    await expect(page.getByTestId('book-folder-2')).toBeVisible({ timeout: 15_000 });
    const contRow = page.getByTestId('book-tree-2').getByTestId(`tree-node-${partId}-cont-2`);
    await expect(contRow).toBeVisible();
    await expect(contRow).toContainText('(cont.)');
    await expect(page.getByTestId('book-tree-1').getByTestId(`tree-node-${partId}`)).toBeVisible();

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

  test('compile-limit select is disabled for a remote --lan client that cannot override it', async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== 'local-native',
      'Compile-limit override is a native-server capability; the browser runtime always allows it.',
    );
    // A remote LAN peer gets can_override_compile_limit: false from /api/info (see the http.rs
    // tests for the server side); the e2e server is loopback-only, so stand in for that answer.
    await page.route('**/api/info', async (route) => {
      const response = await route.fetch();
      const info = await response.json();
      await route.fulfill({
        response,
        json: { ...info, lan_enabled: true, can_override_compile_limit: false },
      });
    });
    await openStudio(page, { width: 1366, height: 860 });
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    await expect(page.getByTestId('settings-compile-limit')).toBeDisabled();
    // The disabled select explains itself on hover; no inline note.
    await expect(
      page.getByTestId('settings-compile-limit').locator('xpath=ancestor-or-self::*[@data-q-tip][1]'),
    ).toHaveAttribute('data-q-tip', /host machine/);
    await expect(page.getByTestId('settings-compile-limit-warning')).toHaveCount(0);
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
  });

  test('tour footer is Back / Next only, and the Save .quire step completes on a real export', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await page.getByTestId('welcome-tutorial-book').click();
    const tour = page.getByTestId('tour-bar');
    await expect(tour).toHaveAttribute('data-quire-tour-step', '1', { timeout: 40_000 });
    await expect(page.getByTestId('tour-prev')).toBeDisabled();
    await expect(page.getByTestId('tour-prev')).toHaveText('Back');
    await expect(page.getByTestId('tour-next')).toHaveText('Next');
    await expect(page.locator('[data-testid^="tour-action-"]')).toHaveCount(0);

    // A dialog opened mid-tour keeps the card clear of its title bar, and the tour never closes it.
    await page.getByTestId('btn-settings').click();
    const settings = page.getByTestId('settings-dialog');
    await expect(settings).toBeVisible();
    await expect(tour).toHaveAttribute('data-docked', 'true');
    // The card rings the dialog's exit (Close) and points at it.
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await expect(tour).not.toHaveAttribute('data-placement', 'corner');
    const overlapsHeader = await page.evaluate(() => {
      const dialogs = Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"]')).filter(
        (el) => el.getBoundingClientRect().width > 0,
      );
      const header = dialogs.at(-1)?.firstElementChild?.getBoundingClientRect();
      const card = document.querySelector('[data-testid="tour-bar"]')!.getBoundingClientRect();
      if (!header) return false;
      const sideBySide = card.right <= header.left || card.left >= header.right;
      return !sideBySide && card.top < header.bottom && card.bottom > header.top;
    });
    expect(overlapsHeader).toBe(false);
    await expect(settings).toBeVisible();
    await settings.getByRole('button', { name: 'Close' }).click();
    await expect(settings).toBeHidden();
    await expect(tour).toHaveAttribute('data-quire-tour-step', '1');

    // Walk to the Save .quire step (9 of 10) with Next.
    for (let step = 2; step <= 9; step++) {
      await page.getByTestId('tour-next').click();
      await expect(tour).toHaveAttribute('data-quire-tour-step', String(step));
      await expect(page.locator('[data-testid^="tour-action-"]')).toHaveCount(0);
    }
    await expect(page.getByTestId('tour-prev')).toBeEnabled();

    // A real export ticks the step and the tour moves on by itself.
    await page.getByTestId('ribbon-tab-file').click();
    // Let the card finish gliding to the File tab's Save button before the step completes.
    await expectStill(tour);
    const download = page.waitForEvent('download');
    await page.getByTestId('ribbon-export-archive').click();
    // The completed step holds still with its tick before the tour moves on.
    await expect(tour).toHaveAttribute('data-celebrating', 'true');
    await expect(page.getByTestId('tour-done-badge')).toBeVisible();
    const heldStill = await tour.evaluate(
      (card) =>
        new Promise<boolean>((resolve) => {
          const boxOf = () => {
            const r = card.getBoundingClientRect();
            return [r.x, r.y, r.width, r.height].join(',');
          };
          const held = boxOf();
          const sample = () => {
            if ((card as HTMLElement).dataset.celebrating !== 'true') resolve(true);
            else if (boxOf() !== held) resolve(false);
            else requestAnimationFrame(sample);
          };
          sample();
        }),
    );
    expect(heldStill).toBe(true);
    const archive = await readFile((await (await download).path())!);
    expect(archive.byteLength).toBeGreaterThan(200);
    await expect(tour).toHaveAttribute('data-quire-tour-step', '10', { timeout: 10_000 });
    await expect(page.getByTestId('tour-next')).toHaveText('Finish');
  });
});
