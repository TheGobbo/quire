import { expect, type Locator, test } from './test';
import { whilePending } from './pendingOperation';
import {
  buildFormattedInlineEpub,
  buildRenamedTestFontTtf,
  buildSampleEpub,
  buildSampleFontZip,
  buildSamplePng,
  buildShortTrailingEpub,
} from './fixtures';
import {
  closeTutorialGuide,
  dismissVisibleNotices,
  expectStill,
  importEpubFromWelcome,
  openAssetsFromPalette,
  openOptionsSection,
  openStudio,
  readDownloadBuffer,
  startTutorialFromWelcome,
} from './helpers';

const SAMPLE_EPUB = buildSampleEpub({ chapters: 4, paragraphsPerChapter: 4 });
const SAMPLE_PNG = buildSamplePng(48, 48);
// Every paragraph holds "straight quotes", a -- dash and a ... ellipsis.
const MANY_CHAPTERS_EPUB = buildSampleEpub({
  title: 'Two Hundred Thirty Chapters',
  chapters: 230,
  paragraphsPerChapter: 2,
});
// Chapter 1 has >80 blocks (intro + figure + 95 paragraphs) to exercise paginated load-more & refresh.
const LONG_CHAPTER_EPUB = buildSampleEpub({
  title: 'Long Chapter Chronicle',
  chapters: 2,
  paragraphsPerChapter: 95,
});

test.describe('Craft Editors: Node Pickers, Chapter Overrides, & Bulk Woodcuts (Dual Runtime)', () => {
  test('the loaded node count includes all children of a group in a partial outline', async ({ page }) => {
    await openStudio(page);
    await importEpubFromWelcome(page, 'many.epub', MANY_CHAPTERS_EPUB, 'Two Hundred Thirty Chapters');
    await page.getByTestId('tree-node-2').click();
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-group-nodes').click();
    await page.getByTestId('group-member-7').click();
    await page.getByTestId('btn-fill-group-range').click();
    await page.getByTestId('confirm-group-nodes').click();
    await expect(page.getByTestId('group-nodes-dialog')).toBeHidden();

    const tree = page.getByTestId('literary-tree');
    const roots = Number(await tree.locator('[aria-level="1"]').first().getAttribute('aria-setsize'));
    const children = tree.locator('[aria-level="2"]').first();
    await expect(children).toHaveAttribute('aria-setsize', '6');
    const more = page.getByTestId('btn-load-more-nodes');
    await expect(more).toContainText(`(${roots + 6} / 231)`);
    await more.click();
    await expect(more).toHaveCount(0);
  });

  test('bulk A–Z initials with overwrite confirmation, per-chapter overrides, and visual node pickers', async ({
    page,
  }) => {
    await page.goto('/studio');

    // 1. Bulk A–Z Woodcut Initials Upload + Overwrite Confirmation (Skip Existing & Replace)
    await openAssetsFromPalette(page);
    await expect(page.getByTestId('assets-dialog')).toBeVisible();
    // The empty shell can open Assets before the engine has started; uploads wait for it.
    await expect(page.getByTestId('assets-bulk-upload-initials')).toBeEnabled({ timeout: 30_000 });

    await page.getByTestId('assets-initials-bulk-file').setInputFiles([
      { name: 'A.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
      { name: 'dropcap_B.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
    ]);
    await expect(page.getByTestId('assets-dialog')).toContainText('init-a');
    await expect(page.getByTestId('assets-dialog')).toContainText('init-b');
    // Uploaded woodcut initials render live thumbnails even before a book is open.
    await expect(page.getByTestId('asset-thumb-initials-init-a')).toBeVisible();
    await expect(page.getByTestId('asset-thumb-initials-init-b')).toBeVisible();

    // Reversing two versions of one letter must change the visible approval.
    const approval = page.getByTestId('assets-overwrite-confirm');
    const rows = approval.getByRole('listitem');
    const edition = (cut: string) =>
      `A-ornamental-alphabet-from-the-winter-collection-${cut}-engraving-on-handmade-paper-final-print.png`;
    for (const [first, duplicate] of [['Oak', 'Ash'], ['Ash', 'Oak']]) {
      await page.getByTestId('assets-initials-bulk-file').setInputFiles(
        [edition(first), 'C_ornate.png', edition(duplicate), 'floral_B.png'].map((name) => ({
          name, mimeType: 'image/png', buffer: SAMPLE_PNG,
        })),
      );
      await expect(rows).toHaveText([`A ${edition(first)}`, 'B floral_B.png']);
      await expect(rows.first().locator('[data-display]')).toHaveAttribute('data-display', new RegExp(first));
      await page.keyboard.press('Escape');
      await expect(approval).toBeHidden();
    }

    // Mixed batch (1 existing + 1 new) prompts overwrite confirmation with Skip Existing option
    await page.getByTestId('assets-initials-bulk-file').setInputFiles([
      { name: 'init-a.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
      { name: 'C_ornate.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
    ]);
    await expect(rows).toHaveText(['A init-a.png']);
    await page.getByTestId('skip-assets-overwrite').click();
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeHidden();
    await expect(page.getByTestId('assets-dialog')).toContainText('init-c');

    // Single initial collision prompts overwrite confirmation with Replace
    await page.getByTestId('assets-initial-file').setInputFiles({
      name: 'replacement-a.png',
      mimeType: 'image/png',
      buffer: SAMPLE_PNG,
    });
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeVisible();
    await page.getByTestId('confirm-assets-overwrite').click();
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeHidden();
    await page.getByTestId('assets-dialog').getByRole('button', { name: 'Close' }).click();

    // 2. Import EPUB -> Per-Chapter Override Editor in Craft Inspector
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'craft-editors-test.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    const overridesHead = page.getByTestId('inspector-tab-overrides');
    if ((await overridesHead.getAttribute('aria-expanded')) !== 'true') {
      await overridesHead.click();
    }
    await expect(overridesHead).toContainText('0');

    await page.getByTestId('override-leading-input').fill('0.25');
    await page.getByTestId('override-leading-input').blur();
    await page.getByTestId('override-tracking-input').fill('-0.01');
    await page.getByTestId('override-tracking-input').blur();
    await page.getByTestId('override-dropcap-select').click();
    await page.getByRole('option', { name: /init-a/ }).click();
    // Chapter starts with a different letter than 'A' -> inline mismatch notice appears
    await expect(page.getByTestId('override-letter-mismatch')).toBeVisible();
    await page.getByTestId('override-apply-btn').click();

    await expect(overridesHead).toContainText('1');
    const firstOverrideRow = page.locator('[data-testid^="override-row-"]').first();
    await expect(firstOverrideRow).toContainText('line spacing +0.25 pt');
    await expect(firstOverrideRow).toContainText(/letter spacing [-−]0\.010\sem/);
    await expect(firstOverrideRow).toContainText('initial init-a');

    // A mismatched illustration preserves the text and leads back to the affected chapter.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-compile-state',
      'ready',
      { timeout: 40_000 },
    );

    const warnings = page.getByTestId('inspector-tab-warnings');
    if (await warnings.getAttribute('aria-expanded') !== 'true') await warnings.click();
    const affected = page.locator('[data-testid^="inspector-warning-"]')
      .filter({ hasText: 'Initial “init-a” skipped.' });
    await expect(affected).toBeVisible();
    await expect(affected.getByTestId('inspector-warning-page')).toBeVisible();
    await affected.getByRole('button', { name: 'Tune' }).click();
    await expect(page.getByTestId('override-dropcap-select')).toContainText('init-a');

    // Deleting an in-use initial warns, cleanly unlinks from typography, and keeps compile green.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(page.getByTestId('assets-dialog')).toBeVisible();
    await page.getByRole('button', { name: 'Remove initial init-a' }).click();
    await expect(page.getByTestId('assets-remove-inuse-confirm')).toBeVisible();
    await page.getByTestId('confirm-remove-inuse-asset').click();
    await expect(page.getByTestId('assets-remove-inuse-confirm')).toBeHidden();
    await page.getByTestId('assets-dialog').getByRole('button', { name: 'Close' }).click();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-compile-state',
      'ready',
      { timeout: 40_000 },
    );

    await expect(affected).toHaveCount(0);
    // Delete individual override cleanly
    await page.locator('[data-testid^="override-delete-"]').first().click();
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('0');
    await page.getByTestId('status-inspector-toggle').click();

    // 3. Group Nodes Visual Picker: enforces contiguity + one-click Fill range
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-group-nodes').click();
    await expect(page.getByTestId('group-nodes-dialog')).toBeVisible();

    const memberCheckboxes = page.locator('[data-testid^="group-member-"]');
    expect(await memberCheckboxes.count()).toBe(4);
    // Chapter 1 is pre-selected; check Chapter 3 to create a non-contiguous gap
    await memberCheckboxes.nth(2).click();
    await expect(page.getByTestId('group-gap-warning')).toBeVisible();
    await expect(page.getByTestId('confirm-group-nodes')).toBeDisabled();

    // One-click Fill range selects Chapters 1–3 contiguously
    await page.getByTestId('btn-fill-group-range').click();
    await expect(page.getByTestId('group-gap-warning')).toBeHidden();
    await expect(page.getByTestId('confirm-group-nodes')).toBeEnabled();

    await page.getByTestId('group-title-input').fill('Part One');
    await page.getByTestId('confirm-group-nodes').click();
    await expect(page.getByTestId('group-nodes-dialog')).toBeHidden();
    await expect(page.getByTestId('left-pane')).toContainText('Part One');
    // Newly created container auto-expands so nested chapters are immediately visible.
    await expect(page.getByTestId('left-pane')).toContainText('Chapter 1');

    // Settings -> Memory & Performance switcher + hover-tip hints work cleanly.
    await page.getByTestId('btn-settings').click();
    await openOptionsSection(page, 'performance', 'settings-dialog');
    await expect(page.getByTestId('settings-memory-profile')).toBeVisible();
    await expect(page.getByTestId('settings-memory-hint')).toHaveCount(0);
    const lowMemBtn = page.getByTestId('memory-profile-low');
    await expectStill(lowMemBtn);
    await page.mouse.move(0, 0);
    await lowMemBtn.hover();
    await expect(page.getByTestId('hover-tooltip')).toContainText('500 pp/book');
    await lowMemBtn.click();
    await page.getByTestId('memory-profile-balanced').click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // 4. Split into Books: inline author_line + exclude Chapter 2 + split at Chapter 4 + round-trip persistence
    await page.getByTestId('ribbon-split-books').click();
    const splitsDialog = page.getByTestId('split-books-dialog');
    await expect(splitsDialog).toBeVisible();
    await page.getByTestId('split-rename-1').click();
    const authorInput = splitsDialog.getByRole('textbox', { name: 'Author line', exact: true });
    await expect(authorInput).toBeVisible();
    await authorInput.fill('Clara Vellum, Ed.');
    await authorInput.press('Enter');

    // Exclude Chapter 2 to verify gapped split preservation on reopen
    const chapterRows = splitsDialog.locator('[data-testid^="split-node-"]');
    const ch2Row = chapterRows.filter({ hasText: /Chapter 2/ }).first();
    await ch2Row.locator('[data-testid^="split-toggle-"]').click();

    // Split at Chapter 4 so Book 1 has [Ch 1, Ch 3] and Book 2 has [Ch 4]
    const ch4Row = chapterRows.filter({ hasText: /Chapter 4/ }).first();
    await ch4Row.locator('[data-testid^="split-here-"]').click();
    await expect(page.getByTestId('split-book-2')).toBeVisible();
    await expect(page.getByTestId('confirm-split-books')).toBeEnabled();

    await page.getByTestId('confirm-split-books').click();
    await expect(splitsDialog).toBeHidden();

    // Reopen Split into Books and verify BOTH custom author_line AND excluded Chapter 2 stay intact!
    await page.getByTestId('ribbon-split-books').click();
    await expect(splitsDialog).toBeVisible();
    await page.getByTestId('split-rename-1').click();
    await expect(splitsDialog.getByRole('textbox', { name: 'Author line', exact: true })).toHaveValue(
      'Clara Vellum, Ed.',
    );
    await page.keyboard.press('Escape');
    await expect(
      splitsDialog.locator('[data-testid^="split-node-"]').filter({ hasText: /Chapter 2/ }).first().locator('[data-testid^="split-toggle-"]'),
    ).toHaveAttribute('aria-label', /Include Chapter 2/);
    await splitsDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(splitsDialog).toBeHidden();

    // Chapter Overrides follows the left-pane selection on Vol 1 (Chapter 1 is inside Book 1)
    await page
      .getByTestId('book-tree-1')
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Chapter 1/ })
      .first()
      .click();
    await page.getByTestId('status-inspector-toggle').click();
    const overridesHead2 = page.getByTestId('inspector-tab-overrides');
    if ((await overridesHead2.getAttribute('aria-expanded')) !== 'true') {
      await overridesHead2.click();
    }
    await expect(page.getByTestId('craft-inspector')).toContainText(/Chapter 1/);
    await page.getByTestId('status-inspector-toggle').click();

    // Verify 2 physical volumes exist
    await page.getByTestId('left-tab-physical').click();
    await expect(page.getByTestId('volume-card-1')).toBeVisible();
    await expect(page.getByTestId('volume-card-2')).toBeVisible();
  });

  test.describe('Inspector field help', () => {
    test.use({ hasTouch: true });

    test('every editable field says what it does on hover, keyboard focus, and a long press', async ({ page }) => {
      await openStudio(page, { width: 1366, height: 860 });
      await importEpubFromWelcome(page, 'short-trailing.epub', buildShortTrailingEpub(), 'Short Trailing Study');
      await page.getByTestId('ribbon-tab-typeset').click();
      await page.getByTestId('ribbon-compile-book').click();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'ready', {
        timeout: 45_000,
      });
      await page.getByTestId('status-inspector-toggle').click();
      for (const section of ['trailing', 'overrides']) {
        const head = page.getByTestId(`inspector-tab-${section}`);
        if ((await head.getAttribute('aria-expanded')) !== 'true') await head.click();
      }
      const tip = page.getByTestId('hover-tooltip');
      const cdp = await page.context().newCDPSession(page);
      for (const [field, effect, limits] of [
        ['inspector-max-leading', /tighter lines/, /\(0 to [\d.]+ pt\)/],
        ['inspector-max-tracking', /tighter letters/, /\(0 to [\d.]+ em\)/],
        ['override-leading-input', /Negative tightens, positive loosens/, /\(-[\d.]+ to [\d.]+ pt\)/],
        ['override-tracking-input', /Negative tightens, positive loosens/, /\(-[\d.]+ to [\d.]+ em\)/],
        ['override-dropcap-select', /in place of the book’s drop cap/, /Book default/],
      ] as const) {
        const control = page.getByTestId(field);
        await control.scrollIntoViewIfNeeded();
        const expectHelp = async (how: string) => {
          await expect(tip, `${field} ${how}`).toHaveText(effect);
          await expect(tip, `${field} ${how}`).toHaveText(limits);
          await expect(tip, `${field} ${how}`).toBeInViewport({ ratio: 1 });
        };
        await control.hover();
        await expectHelp('hover');
        await page.mouse.move(400, 400);
        await expect(tip).toBeHidden();

        await control.focus();
        await page.keyboard.press('Shift+Tab');
        await page.keyboard.press('Tab');
        await expect(control).toBeFocused();
        await expectHelp('keyboard');
        await control.blur();
        await expect(tip).toBeHidden();

        const box = (await control.boundingBox())!;
        await cdp.send('Input.dispatchTouchEvent', {
          type: 'touchStart',
          touchPoints: [{ x: box.x + 12, y: box.y + box.height / 2 }],
        });
        await expectHelp('long press');
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
        // Any key closes a tip. Escape would also close the Inspector.
        await page.keyboard.press('Shift');
        await expect(tip).toBeHidden();
      }
    });
  });

  test('a split retains old overrides without counting or editing them as printed settings', async ({ page }) => {
    const studio = await openStudio(page);
    const id = (name: string) => page.getByTestId(name);
    const section = id('inspector-tab-overrides');
    const row = id('override-row-3');
    await id('input-import-file').setInputFiles({
      name: 'repeated.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from([1, 2, 3, 4].map((i) => `# Shared\n\nManuscript ${i}.`).join('\n\n')),
    });
    await id('tree-node-3').click();
    await id('status-inspector-toggle').click();
    await section.click();
    const tracking = id('override-tracking-input');
    await tracking.fill('0.04');
    await tracking.blur();
    await id('override-apply-btn').click();
    await expect(row).toContainText('+0.040 em');
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await id('ribbon-tab-structure').click();
    await id('ribbon-split-here').click();
    await expect(id('book-folder-2')).toBeVisible();
    await id('tree-node-1').click();
    await expect(section).toHaveAccessibleName('Chapter Overrides, 0');
    await expect(row).toContainText('Inactive');
    await expect(id('override-delete-3')).toHaveAccessibleName(/Book 1/);
    const tune = row.getByRole('button', { name: /Tune.*Book 2/ });
    await tune.click();
    await expect(section).toHaveAccessibleName('Chapter Overrides, 1');
    await expect(id('override-editor-3')).toContainText('Book 2');
    await expect(tracking).toHaveValue('0.04');
    await tracking.fill('0.02');
    await tracking.blur();
    await id('override-apply-btn').click();
    await expect(row).toContainText('+0.020 em');
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await id('tree-node-1').click();
    await expect(row).toContainText('+0.040 em');
    await expect(id('override-clear-all-btn')).toContainText('Book 1');
    await id('override-clear-all-btn').click();
    await expect(row).toHaveCount(0);
    await id('tree-node-3').click();
    await expect(row).toContainText('+0.020 em');
    await id('override-reset-btn').click();
    await expect(section).toHaveAccessibleName('Chapter Overrides, 0');
    await id('btn-undo').click();
    await expect(row).toContainText('+0.020 em');
  });

  test('excluded chapters with the same title keep their own controls beyond the outline window', async ({ page }) => {
    const studio = await openStudio(page);
    const id = (name: string) => page.getByTestId(name);
    const manuscript = Array.from({ length: 62 }, (_, i) => `# Shared\n\nParagraph ${i}.`).join('\n\n');
    await id('input-import-file').setInputFiles({
      name: 'outline.md', mimeType: 'text/markdown', buffer: Buffer.from(manuscript),
    });
    await id('btn-load-more-nodes').click();
    await id('status-inspector-toggle').click();
    await id('inspector-tab-overrides').click();
    for (const [node, value] of [[61, '0.5'], [62, '1.25']] as const) {
      await id('left-pane-scroll').evaluate((el) => { el.scrollTop = el.scrollHeight; });
      await id(`tree-node-${node}`).click();
      await expect(id(`override-editor-${node}`)).toBeVisible();
      await id('override-leading-input').fill(value);
      await id('override-apply-btn').click();
      await expect(id(`override-row-${node}`)).toBeVisible();
      await expect(studio).toHaveAttribute('data-quire-busy', '');
      await id(`toggle-exclude-${node}`).click();
      await expect(id(`override-row-${node}`)).toContainText('Excluded');
    }
    await id('ribbon-tab-file').click();
    const download = page.waitForEvent('download');
    await id('ribbon-export-archive').click();
    const buffer = await readDownloadBuffer(await download);
    await page.reload();
    await id('welcome-dropzone').waitFor();
    await id('input-import-file').setInputFiles({ name: 'outline.quire', mimeType: 'application/zip', buffer });
    await expect(id('btn-load-more-nodes')).toBeVisible();
    await id('status-inspector-toggle').click();
    await id('inspector-tab-overrides').click();
    await expect(id('inspector-tab-overrides')).toHaveAccessibleName('Chapter Overrides, 0');
    await id('override-row-62').getByRole('button', { name: /Tune.*62 · Shared/ }).click();
    await expect(id('override-leading-input')).toHaveValue('1.25');
    await id('override-reset-btn').click();
    await expect(id('override-row-62')).toHaveCount(0);
    await expect(id('override-row-61')).toContainText('61 · Shared');
    await expect(id('override-row-61')).toContainText('+0.50 pt');
  });

  test('an override draft keeps changed fields while the others follow Undo and Redo', async ({ page }) => {
    const studio = await openStudio(page);
    const id = (name: string) => page.getByTestId(name);
    await id('input-import-file').setInputFiles({
      name: 'spacing.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from('# Opening\n\nA new book.\n\n# Ending\n\nThe end.'),
    });
    await id('status-inspector-toggle').click();
    await id('inspector-tab-overrides').click();
    const leading = id('override-leading-input');
    const tracking = id('override-tracking-input');
    const apply = id('override-apply-btn');
    await tracking.fill('0.02');
    await apply.click();
    await expect(id('override-row-1')).toContainText('+0.020 em');
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await leading.fill('1');
    await id('tree-node-2').click();
    await id('tree-node-1').click();
    await expect(leading).toHaveValue('1');
    for (const [action, current] of [['undo', '0'], ['redo', '0.02'], ['undo', '0']] as const) {
      await id(`btn-${action}`).click();
      await expect(tracking).toHaveValue(current);
      await expect(leading).toHaveValue('1');
    }
    await apply.click();
    await expect(id('override-row-1')).toContainText('+1.00 pt');
    await expect(id('override-row-1')).not.toContainText('letter spacing');
    await leading.fill('0');
    await apply.click();
    await expect(id('override-row-1')).toHaveCount(0);
    await expect(apply).toBeDisabled();
  });

  test('split and merge previews account for printed inserts before and after Apply', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'inserts.epub', SAMPLE_EPUB, 'The Bindery Chronicles');
    const id = (key: string) => page.getByTestId(key);
    await id('ribbon-tab-edit').click();
    await id('ribbon-book-pages').click();
    await id('book-pages-add-btn').click();
    await id('book-pages-add-kind-blank_leaf').click();
    await id('book-pages-add-confirm').click();
    await id('book-pages-close').click();
    await id('ribbon-tab-structure').click();
    for (const extra of [true, false]) {
      await id('ribbon-split-books').click();
      await expect(id('split-book-1')).toBeVisible();
      await expect(id('splits-impact')).toHaveCount(0);
      if (extra) {
        const row = page.locator('[data-testid^="split-node-"]').filter({ hasText: 'Chapter 3' }).first();
        await row.hover();
        await row.locator('[data-testid^="split-here-"]').click();
      } else {
        await id('split-merge-2').click();
      }
      const change = extra ? '1 extra insert will print.' : '1 insert will no longer print.';
      await expect(id('splits-impact')).toHaveText(change);
      await id('confirm-split-books').click();
      await expect(id('split-books-dialog')).toBeHidden();
      await expect(id('toast-warn')).toContainText(change);
      await dismissVisibleNotices(page);
    }
  });

  test('Docked workspace headers align and review actions share a height at compact and full widths', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
    await openStudio(page, { width: 1024, height: 768 });
    await importEpubFromWelcome(page, 'headers.epub', SAMPLE_EPUB, 'The Bindery Chronicles');
    await page.getByTestId('view-mode-edit').click();

    const headers = page.locator('[data-q-slot="pane-header"]');
    const checkHeaders = async () => {
      await expect(headers).toHaveCount(3);
      for (const width of [1024, 1366]) {
        await page.setViewportSize({ width, height: 768 });
        await expect.poll(() => headers.evaluateAll((panes) => {
          const rows = panes.map((pane) => pane.getBoundingClientRect());
          const bottoms = rows.map((row) => row.bottom);
          const centres = panes.flatMap((pane) =>
            [...pane.querySelectorAll('button, [role="radio"]')].map((control) => {
              const box = control.getBoundingClientRect();
              return box.top + box.height / 2;
            }),
          );
          const spread = (values: number[]) => Math.max(...values) - Math.min(...values);
          return Math.max(spread(bottoms), spread(centres));
        })).toBeLessThanOrEqual(1);
      }
    };
    const checkReviewFooter = async (mode: 'smart' | 'replace') => {
      // The German Apply label wraps in a compact panel. Both actions should fill that row.
      await page.setViewportSize({ width: 900, height: 768 });
      const buttons = page.getByTestId(`btn-${mode}-apply`).locator('..').getByRole('button');
      await expect(buttons).toHaveCount(2);
      await expect.poll(() => buttons.evaluateAll(([close, apply]) => {
        const a = close.getBoundingClientRect();
        const b = apply.getBoundingClientRect();
        return Math.max(Math.abs(a.top - b.top), Math.abs(a.bottom - b.bottom));
      })).toBeLessThanOrEqual(1);
    };

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await checkHeaders();
    await page.getByTestId('craft-inspector-close').click();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('text-result-view')).toBeVisible();
    await checkHeaders();
    await checkReviewFooter('smart');
    await page.getByTestId('ribbon-find-replace').click();
    await page.getByTestId('btn-quick-find-review').click();
    await expect(page.getByTestId('find-replace-dialog')).toBeVisible();
    await checkHeaders();
    await checkReviewFooter('replace');
  });

  for (const mode of ['smart', 'replace'] as const) {
    test(`${mode} review keeps a part title separate from changes to its chapters`, async ({ page }) => {
      await openStudio(page);
      await page.getByTestId('input-import-file').setInputFiles({
        name: 'parts.md',
        mimeType: 'text/markdown',
        buffer: Buffer.from(
          '# Part One...\n\n## Alpha...\n\nPaper.\n\n## Beta\n\nThread.\n\n' +
          '# Part Two...\n\n## Delta\n\nCloth.\n\n## Theta\n\nInk.',
        ),
      });
      const firstPart = page.getByTestId('tree-node-1');
      const chapter = page.getByTestId('tree-node-2');
      await expect(firstPart).toContainText('Part One...');
      await page.getByTestId('ribbon-tab-edit').click();
      if (mode === 'smart') {
        await page.getByTestId('ribbon-smart-typography').click();
      } else {
        await page.getByTestId('ribbon-find-replace').click();
        await page.getByTestId('input-find-text').fill('...');
        await page.getByTestId('input-replace-text').fill('…');
        await page.getByTestId('find-include-titles').click();
        await page.getByTestId('btn-quick-find-review').click();
      }

      const groups = page.locator('[data-testid^="edit-group-"][aria-expanded]');
      await expect(groups).toHaveCount(3);
      await expect(page.getByTestId('edit-totals')).toContainText('3 items');
      await expect(page.getByTestId('text-edit-view').getByText(/· 1 word$/)).toBeVisible();
      await page.getByTestId('edit-group-apply-1').click();
      await expect(firstPart).toContainText('Part One…');
      await expect(chapter).toContainText('Alpha...');
      await expect(groups).toHaveCount(2);
      await page.getByTestId('btn-undo').click();
      await expect(firstPart).toContainText('Part One...');
      await expect(groups).toHaveCount(3);

      await page.getByTestId('edit-group-1').click();
      await page.getByTestId('edit-occ-check-1-title-0').click();
      await expect(page.getByTestId('edit-skipped-badge')).toBeVisible();
      await page.getByTestId(`btn-${mode}-apply`).click();
      await expect(chapter).toContainText('Alpha…');
      await expect(firstPart).toContainText('Part One...');
      await expect(groups).toHaveCount(1);
    });
  }

  test('Smart Typography and Find & Replace group a 230-chapter book by chapter with per-rule counts', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'many.epub', MANY_CHAPTERS_EPUB, 'Two Hundred Thirty Chapters');
    const totalOf = async (panel: ReturnType<typeof page.getByTestId>) =>
      Number(((await panel.getByTestId('edit-totals').innerText()).match(/[\d,]+/)?.[0] ?? '0').replace(/,/g, ''));
    const groupToggles = (panel: ReturnType<typeof page.getByTestId>) =>
      panel.locator('[data-testid^="edit-group-"][aria-expanded]');

    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smart = page.getByTestId('smart-typography-dialog');
    await expect(smart).toBeVisible();
    await expect(smart.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 30_000 });

    // One checkbox per rule in LeftPane's Rules section, each with its count.
    const rulesPane = page.getByTestId('edit-rules-pane');
    for (const rule of ['ellipsis', 'dashes', 'double_quotes'] as const) {
      const box = rulesPane.getByTestId(`smart-rule-${rule}`);
      await expect(box).toBeChecked();
      await expect(box.locator('xpath=ancestor::div[1]')).toContainText(/\d+/);
    }
    const allRules = await totalOf(smart);
    expect(allRules).toBeGreaterThan(2_000);

    // Virtualized tree scrolls cleanly to Chapter 230, opens it, and loads its change rows.
    const reviewTree = smart.getByTestId('edit-review-tree');
    await reviewTree.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    const lastGroup = groupToggles(smart).filter({ hasText: 'Chapter 230' }).first();
    await expect(lastGroup).toBeVisible({ timeout: 15_000 });
    await expect(lastGroup).toHaveAttribute('aria-expanded', 'false');
    await lastGroup.click();
    await expect(lastGroup).toHaveAttribute('aria-expanded', 'true');
    const lastNodeId = (await lastGroup.getAttribute('data-testid'))!.replace('edit-group-', '');
    await expect(smart.locator(`[data-testid^="diff-card-${lastNodeId}-"]`).first()).toBeVisible({
      timeout: 30_000,
    });

    // Unticking a rule lowers the total; ticking it again restores it.
    await rulesPane.getByTestId('smart-rule-double_quotes').click();
    await expect(rulesPane.getByTestId('smart-rule-double_quotes')).not.toBeChecked();
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBeLessThan(allRules);
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBeGreaterThan(0);
    await rulesPane.getByTestId('smart-rule-double_quotes').click();
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBe(allRules);

    // Find & Replace opens Quick Find first, then Review groups its matches across 230 chapters.
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.getByTestId('btn-quick-find-review').click();
    const find = page.getByTestId('find-replace-dialog');
    await expect(find).toBeVisible();
    await rulesPane.getByTestId('input-find-text').fill('craftsperson');
    await expect.poll(() => totalOf(find), { timeout: 30_000 }).toBe(460);
    const findTree = find.getByTestId('edit-review-tree');
    await findTree.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    const lastFindGroup = groupToggles(find).filter({ hasText: 'Chapter 230' }).first();
    await expect(lastFindGroup).toBeVisible({ timeout: 15_000 });
    await expect(lastFindGroup).toContainText('2');
  });

  test('Text view refreshes blocks beyond index 80 after Smart Typography and Find & Replace', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'long-chapter.epub', LONG_CHAPTER_EPUB, 'Long Chapter Chronicle');

    // Switch to Text view and paginate Chapter 1 past the initial 80-block page.
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const loadMore = page.getByTestId('btn-load-more-blocks');
    await expect(loadMore).toBeVisible();
    await loadMore.click();

    const lateBlock = page.getByTestId('block-prose-1-85');
    await expect(lateBlock).toBeVisible({ timeout: 15_000 });
    await expect(lateBlock).toContainText(/"Precision," she noted --/);
    await expect(lateBlock).toContainText(/craftsperson/);

    // Apply Smart Typography -> block 85 refreshes live via refreshLoadedChapter.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smart = page.getByTestId('smart-typography-dialog');
    await expect(smart).toBeVisible();
    await expect(smart.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 20_000 });
    await smart.getByTestId('btn-smart-apply').click();
    await expect(smart).toBeHidden({ timeout: 20_000 });

    await expect(lateBlock).toContainText(/“Precision,” she noted —/, { timeout: 15_000 });

    // Apply Find & Replace via Review -> block 85 refreshes live again without losing loaded blocks.
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.getByTestId('btn-quick-find-review').click();
    const find = page.getByTestId('find-replace-dialog');
    const rulesPane = page.getByTestId('edit-rules-pane');
    await expect(find).toBeVisible();
    await rulesPane.getByTestId('input-find-text').fill('craftsperson');
    await rulesPane.getByTestId('input-replace-text').fill('bookbinder');
    await expect(find.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 20_000 });
    await find.getByTestId('btn-replace-apply').click();
    await expect(find).toBeHidden({ timeout: 20_000 });

    await expect(lateBlock).toContainText(/bookbinder/, { timeout: 15_000 });
    await expect(lateBlock).not.toContainText(/craftsperson/);
  });

  test('title and nested marks follow the selected diff in plain and markup views', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'formatted.epub', buildFormattedInlineEpub(), 'Typesetter Proof');
    const id = (name: string) => page.getByTestId(name);
    const text = id('text-edit-view');
    const view = (name: 'After' | 'Now') =>
      id('text-result-view').getByRole('radio', { name, exact: true });
    await id('view-mode-edit').click();
    await id('ribbon-tab-edit').click();
    await id('ribbon-find-replace').click();
    await id('input-find-text').fill('h');
    await id('input-replace-text').fill('X');
    await id('find-include-titles').click();
    await id('btn-quick-find-review').click();
    await expect(view('Now')).toBeChecked();
    await view('After').click();
    const title = text.locator('h2 mark').first();
    const quote = text.locator('blockquote mark').first();
    const list = text.locator('li strong mark').last();

    await expect(title).toHaveText('X');
    await expect(quote).toHaveText('X');
    await expect(list).toHaveText('X');
    await quote.click();
    await expect(quote).toHaveAttribute('aria-current', 'true');
    const key = await quote.getAttribute('data-ed-mark-key');
    const check = id(`edit-occ-check-${key!.replaceAll(':', '-')}`);
    await check.click();
    await expect(check).toHaveAttribute('aria-checked', 'false');

    for (const markup of [false, true]) {
      if (markup) await id('btn-toggle-markup-mode').click();
      await view('Now').click();
      for (const hit of [title, quote, list]) await expect(hit).toHaveText('h');
      await view('After').click();
      await expect(title).toHaveText('X');
      await expect(quote).toHaveText('h');
      await expect(list).toHaveText('X');
      await list.click();
      await expect(list).toHaveAttribute('aria-current', 'true');
    }

    const shown = text.locator('h2, blockquote, li strong');
    const expected = await shown.allTextContents();
    await id('btn-replace-apply').click();
    await expect(id('btn-undo')).toBeEnabled();
    await id('btn-edit-review-close').click();
    await expect(text.locator('mark')).toHaveCount(0);
    await expect(shown).toHaveText(expected);
  });

  test('Text view marks every change of the open chapter and shows each review result through Now | After', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'long-chapter.epub', LONG_CHAPTER_EPUB, 'Long Chapter Chronicle');
    await page.getByTestId('view-mode-edit').click();
    await page.getByTestId('btn-load-more-blocks').click();
    const lateBlock = page.getByTestId('block-prose-1-85');
    await expect(lateBlock).toBeVisible({ timeout: 15_000 });

    const resultView = page.getByTestId('text-result-view');
    const viewOption = (name: 'Now' | 'After') => resultView.getByRole('radio', { name, exact: true });
    await expect(resultView).toHaveCount(0);

    // Smart Typography opens on Now: the current text, where every paragraph with a straight
    // quote carries a mark, the ones past the review list's first page included.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smart = page.getByTestId('smart-typography-dialog');
    await expect(smart.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 20_000 });
    await expect(viewOption('Now')).toBeChecked();
    await expect(lateBlock).toContainText(/"Precision," she noted --/);
    await expect(lateBlock.locator('mark[data-ed-mark-key]').first()).toBeVisible({ timeout: 20_000 });
    const unmarked = await page.locator('[data-testid^="block-prose-1-"]').evaluateAll((blocks) =>
      blocks
        .filter((b) => /["']/.test(b.textContent ?? '') && !b.querySelector('mark[data-ed-mark-key]'))
        .map((b) => b.getAttribute('data-testid')),
    );
    expect(unmarked).toEqual([]);

    // After reads the chapter as the core will leave it.
    await viewOption('After').click();
    await expect(lateBlock).toContainText(/“Precision,” she noted —/, { timeout: 20_000 });
    await expect(lateBlock.locator('mark[data-ed-result]').first()).toBeVisible();

    // Find & Replace review opens on Now as well; After draws the replacement in place.
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.getByTestId('btn-quick-find-review').click();
    const find = page.getByTestId('find-replace-dialog');
    const rulesPane = page.getByTestId('edit-rules-pane');
    await expect(find).toBeVisible();
    // With a review open the pane is narrow at 1366 and 1024 wide. The block tools stand in the
    // margin there, so they cover no first line, and a match near a first line's end ("bindery"
    // ends the first line of each paragraph at these widths) takes a real click.
    await rulesPane.getByTestId('input-find-text').fill('bindery');
    await expect(lateBlock.locator('mark[data-ed-mark-key]').first()).toBeVisible({ timeout: 20_000 });
    for (const width of [1366, 1024]) {
      await page.setViewportSize({ width, height: 860 });
      const firstLines = () =>
        page.locator('[data-testid^="block-prose-1-"]').evaluateAll((proses) => {
          const covered: string[] = [];
          let nearestEnd = { index: -1, gap: Number.POSITIVE_INFINITY };
          const marks = [...document.querySelectorAll('mark[data-ed-mark-key]')];
          for (const prose of proses) {
            // The tool rail is the parent of the block's Delete button.
            const tools = prose
              .closest('[data-block-index]')
              ?.querySelector('[data-testid^="delete-block-"]')?.parentElement;
            const range = document.createRange();
            range.selectNodeContents(prose);
            const lines = [...range.getClientRects()];
            if (!tools || lines.length === 0) continue;
            const top = Math.min(...lines.map((r) => r.top));
            const first = lines.filter((r) => r.top < top + 4);
            const lineEnd = Math.max(...first.map((r) => r.right));
            const t = tools.getBoundingClientRect();
            const overlaps = first.some(
              (r) =>
                Math.min(t.right, r.right) - Math.max(t.left, r.left) > 0.5 &&
                Math.min(t.bottom, r.bottom) - Math.max(t.top, r.top) > 0.5,
            );
            if (overlaps) covered.push(prose.getAttribute('data-testid') ?? '');
            for (const mark of prose.querySelectorAll('mark[data-ed-mark-key]')) {
              const m = mark.getBoundingClientRect();
              if (m.top < top + 4 && lineEnd - m.right < nearestEnd.gap) {
                nearestEnd = { index: marks.indexOf(mark), gap: lineEnd - m.right };
              }
            }
          }
          return { covered, nearestEnd: nearestEnd.index };
        });
      await expect.poll(async () => (await firstLines()).covered).toEqual([]);
      const { nearestEnd } = await firstLines();
      expect(nearestEnd).toBeGreaterThanOrEqual(0);
      const endMark = page.locator('mark[data-ed-mark-key]').nth(nearestEnd);
      await endMark.click();
      await expect(endMark).toHaveAttribute('aria-current', 'true');
    }
    await page.setViewportSize({ width: 1366, height: 860 });
    await rulesPane.getByTestId('input-find-text').fill('craftsperson');
    await rulesPane.getByTestId('input-replace-text').fill('bookbinder');
    await expect(find.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 20_000 });
    await expect(viewOption('Now')).toBeChecked();
    await viewOption('After').click();
    await expect(lateBlock.locator('mark[data-ed-result]')).toContainText('bookbinder', { timeout: 20_000 });
    await expect(lateBlock).not.toContainText('craftsperson');
    // Review marks take the rules' colours, whatever the accent: green for what comes in.
    const tokenColour = (token: string) =>
      page.evaluate((name) => {
        const probe = document.createElement('span');
        probe.style.color = `var(${name})`;
        document.body.append(probe);
        const colour = getComputedStyle(probe).color;
        probe.remove();
        return colour;
      }, token);
    const addition = lateBlock.locator('mark[data-ed-result]').first();
    await expect(addition).toHaveCSS('color', await tokenColour('--q-ok'));
    // Keep the same contrast as the rule chips even over selected and unsaved paragraphs.
    const surface = await tokenColour('--q-bg-surface');
    await expect(addition).toHaveCSS('background-color', surface);
    await viewOption('Now').click();
    await expect(lateBlock).toContainText('craftsperson');
    await expect(lateBlock).not.toContainText('bookbinder');

    // An empty Replace deletes the match: After keeps it visible, struck through, and clickable.
    await viewOption('After').click();
    await rulesPane.getByTestId('input-replace-text').fill('');
    const deletion = lateBlock.locator('mark[data-ed-result][data-ed-deleted]');
    await expect(deletion).toHaveText('craftsperson', { timeout: 20_000 });
    await expect(deletion).toHaveCSS('text-decoration-line', 'line-through');
    // A deletion is text that goes, so it stays red in After.
    await expect(deletion).toHaveCSS('color', await tokenColour('--q-danger'));
    await expect(deletion).toHaveCSS('background-color', surface);
    await deletion.click();
    await expect(deletion).toHaveAttribute('aria-current', 'true');
  });

  // A narrow Text view stands each block's tools in an upright column in the right margin, taller
  // than a one-line block. Only the block pointed at or worked in opens its column, on top, so
  // neighbouring short blocks never cover each other's tools.
  for (const { label, viewport } of [
    { label: 'Web tight with a review open', viewport: { width: 1024, height: 768 } },
    { label: 'a phone', viewport: { width: 390, height: 844 } },
  ]) {
    test(`neighbouring one-line kept blocks never cover each other's tools on ${label}`, async ({ page }) => {
      const phone = viewport.width < 600;
      await openStudio(page, viewport);
      await importEpubFromWelcome(page, 'long-chapter.epub', LONG_CHAPTER_EPUB, 'Long Chapter Chronicle');
      await page.getByTestId('view-mode-edit').click();
      await expect(page.getByTestId('text-edit-view')).toBeVisible();

      const cards = [3, 4].map((index) => page.getByTestId(`block-card-1-${index}`));
      const prose = (card: Locator) => card.locator('[data-testid^="block-prose-"]');
      for (const card of cards) {
        await prose(card).click();
        await card.locator('[data-testid^="block-editor-"]').fill('A "short" line.');
        await page.locator('[data-testid^="save-block-"]:visible').first().click();
        await expect(prose(card)).toHaveText('A "short" line.');
      }
      for (const card of cards) {
        await prose(card).hover();
        const keep = card.locator('[data-testid^="keep-with-next-"]');
        await keep.click();
        await expect(keep).toHaveAttribute('aria-pressed', 'true');
      }
      await dismissVisibleNotices(page);

      // Marks in both blocks: the Smart Typography review on the web, Quick Find on the phone.
      await page.getByTestId('ribbon-tab-edit').click();
      if (phone) {
        await page.getByTestId('ribbon-find-replace').click();
        await page.getByTestId('input-find-text').fill('short');
      } else {
        await page.getByTestId('ribbon-smart-typography').click();
        await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
      }
      for (const card of cards) {
        await expect(card.locator('mark[data-ed-mark-key]').first()).toBeVisible({ timeout: 20_000 });
      }

      // The tool columns that are open (visible and taking the pointer), with their boxes.
      const openColumns = () =>
        page.locator('[data-testid^="block-card-1-"]').evaluateAll((blocks) =>
          blocks.flatMap((block) => {
            const tools = block.querySelector('[data-testid^="delete-block-"]')?.parentElement;
            if (!tools) return [];
            const style = getComputedStyle(tools);
            if (Number(style.opacity) < 0.5 || style.pointerEvents === 'none') return [];
            const r = tools.getBoundingClientRect();
            return [{ id: block.getAttribute('data-testid'), top: r.top, bottom: r.bottom, left: r.left, right: r.right }];
          }),
        );
      type Box = Awaited<ReturnType<typeof openColumns>>[number];
      const intersecting = (columns: Box[]) =>
        columns.flatMap((a, i) =>
          columns
            .slice(i + 1)
            .filter(
              (b) =>
                Math.min(a.right, b.right) > Math.max(a.left, b.left) &&
                Math.min(a.bottom, b.bottom) > Math.max(a.top, b.top),
            )
            .map((b) => `${a.id} ${b.id}`),
        );

      // At rest no kept block holds its column open; its rule in the left margin shows the keep.
      await page.mouse.move(1, 1);
      await expect.poll(async () => (await openColumns()).length).toBe(0);

      for (const card of cards) {
        const id = await card.getAttribute('data-testid');
        await prose(card).hover();
        await expect.poll(async () => (await openColumns()).map((c) => c.id)).toEqual([id]);
        expect(intersecting(await openColumns())).toEqual([]);
        const tools = card.locator('[data-testid^="delete-block-"]').locator('..').getByRole('button');
        await expect(tools).toHaveCount(3);
        for (const tool of await tools.all()) {
          await prose(card).hover();
          await tool.click({ trial: true, timeout: 3_000 });
        }
        // A mark beside the open column takes a real click; in the review it becomes the picked one.
        const mark = card.locator('mark[data-ed-mark-key]').first();
        await mark.click();
        if (!phone) await expect(mark).toHaveAttribute('aria-current', 'true');
      }
    });
  }

  test('Google Fonts link, font .zip archive upload with conflict prompt, and vertically resizable Craft Inspector', async ({
    page,
  }) => {
    const uniquePrefix = `ZipFont${Date.now().toString(36)}`;
    const fontZip = buildSampleFontZip(uniquePrefix);

    await openStudio(page, { width: 1366, height: 860 });

    // 1. Craft Assets & Fonts: Google Fonts link + direct .zip extraction + conflict overwrite + cleanup
    await openAssetsFromPalette(page);
    const assetsDialog = page.getByTestId('assets-dialog');
    await expect(assetsDialog).toBeVisible();

    const googleFontsLink = page.getByTestId('assets-google-fonts-link');
    await expect(googleFontsLink).toBeVisible();
    await expect(googleFontsLink).toHaveAttribute('href', 'https://fonts.google.com/');
    await expect(googleFontsLink).toHaveAttribute('target', '_blank');
    await expect(googleFontsLink).toHaveAttribute('rel', /noopener/);

    await page.getByTestId('assets-font-file').setInputFiles({
      name: `${uniquePrefix}.zip`,
      mimeType: 'application/zip',
      buffer: fontZip,
    });
    // The bundle's faces are Liberation Serif under new names: one family row lists both files.
    const zipFamily = assetsDialog.getByTestId('assets-font-Liberation Serif');
    const zipFiles = zipFamily.locator('[data-q-tip]');
    await expect(zipFiles).toHaveAttribute('data-q-tip', new RegExp(`${uniquePrefix}-Regular\\.ttf`), {
      timeout: 15_000,
    });
    await expect(zipFiles).toHaveAttribute('data-q-tip', new RegExp(`${uniquePrefix}-Italic\\.ttf`));

    // Re-uploading the same .zip prompts Overwrite Confirmation cleanly without an error toast.
    await page.getByTestId('assets-font-file').setInputFiles({
      name: `${uniquePrefix}.zip`,
      mimeType: 'application/zip',
      buffer: fontZip,
    });
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeVisible({ timeout: 15_000 });
    await page.getByTestId('confirm-assets-overwrite').click();
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeHidden();

    // Clean up uploaded multi-file font family (confirms before deleting >1 file) so Local Native library stays spotless.
    await zipFamily.getByRole('button', { name: 'Remove font Liberation Serif' }).click();
    const multiFileConfirm = page.getByTestId('assets-remove-inuse-confirm');
    await expect(multiFileConfirm).toBeVisible({ timeout: 10_000 });
    await page.getByTestId('confirm-remove-inuse-asset').click();
    await expect(multiFileConfirm).toBeHidden();
    await expect(zipFamily).toHaveCount(0);
    await assetsDialog.getByRole('button', { name: 'Close' }).click();
    await expect(assetsDialog).toBeHidden();

    // 1b. Mismatched-filename font overwrite drops replaced family & removal triggers in-use confirm on BOTH WASM and Local Native
    await importEpubFromWelcome(page, 'inspector-resize.epub', SAMPLE_EPUB, 'The Bindery Chronicles');
    const mysteryName = `mystery-${Date.now().toString(36)}.ttf`;
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(assetsDialog).toBeVisible();
    await page.getByTestId('assets-font-file').setInputFiles({
      name: mysteryName,
      mimeType: 'font/ttf',
      buffer: buildRenamedTestFontTtf('Quire Book Serif'),
    });
    await expect(
      assetsDialog.getByTestId('assets-font-Quire Book Serif').locator('[data-q-tip]'),
    ).toHaveAttribute('data-q-tip', mysteryName, { timeout: 15_000 });

    // Overwrite exact same filename with a different family -> old family must disappear immediately without reload
    await page.getByTestId('assets-font-file').setInputFiles({
      name: mysteryName,
      mimeType: 'font/ttf',
      buffer: buildRenamedTestFontTtf('Quire Test Serif'),
    });
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeVisible({ timeout: 15_000 });
    await page.getByTestId('confirm-assets-overwrite').click();
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeHidden();
    await expect(assetsDialog).toContainText('Quire Test Serif', { timeout: 15_000 });
    await expect(assetsDialog).not.toContainText('Quire Book Serif');
    await assetsDialog.getByRole('button', { name: 'Close' }).click();
    await expect(assetsDialog).toBeHidden();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('select-font-family').click();
    await expect(page.getByRole('option', { name: 'Quire Book Serif' })).toHaveCount(0);
    await page.getByRole('option', { name: 'Quire Test Serif' }).click();
    await expect(page.getByTestId('select-font-family')).toContainText('Quire Test Serif');
    // Removal refuses until the font choice, this book's first edit, has reached the engine.
    await expect(page.getByTestId('btn-undo')).toBeEnabled();

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(assetsDialog).toBeVisible();
    await page.getByRole('button', { name: 'Remove font Quire Test Serif' }).click();
    const inUseConfirm = page.getByTestId('assets-remove-inuse-confirm');
    await expect(inUseConfirm).toBeVisible({ timeout: 10_000 });
    await page.getByTestId('confirm-remove-inuse-asset').click();
    await expect(inUseConfirm).toBeHidden();
    await expect(assetsDialog.getByTestId('assets-font-Quire Test Serif')).toHaveCount(0);
    await assetsDialog.getByRole('button', { name: 'Close' }).click();
    await expect(assetsDialog).toBeHidden();

    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(page.getByTestId('select-font-family')).toContainText('Liberation Serif');

    // 2. Right-hand Craft Inspector dock sits beside the canvas and shares its slot with EditToolPanel
    await page.getByTestId('status-inspector-toggle').click();
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();
    const inspBox = (await inspector.boundingBox())!;
    const canvasBox = (await page.getByTestId('canvas-area').boundingBox())!;
    expect(inspBox.x).toBeGreaterThanOrEqual(canvasBox.x + canvasBox.width - 2);

    // Opening Smart Typography replaces Craft Inspector in the shared right-hand workspace slot
    await page.getByTestId('view-mode-edit').click();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    await expect(inspector).toBeHidden();

    // Reopening Craft Inspector replaces Smart Typography cleanly
    await page.getByTestId('status-inspector-toggle').click();
    await expect(inspector).toBeVisible();
    await expect(page.getByTestId('smart-typography-dialog')).toHaveCount(0);

    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.runtimeErrors).toEqual([]);
    expect(audit.horizontalOverflows).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
  });

  test('pinned Inspector headings conceal moving rows and leave focused actions visible', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 425 });
    await importEpubFromWelcome(page, 'short.epub', buildShortTrailingEpub(), 'Short Trailing Study');
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-export-reading-pdf').click();
    await page.getByTestId('preflight-inspect').click({ timeout: 60_000 });
    const inspector = page.getByTestId('craft-inspector');
    const body = inspector.getByTestId('craft-inspector-body');
    const head = inspector.getByTestId('inspector-tab-trailing');
    const link = body.locator('[data-testid^="trailing-page-"]').first();
    await expect(link).toBeVisible();
    // Give the short fixture enough room to scroll in both the dock and the phone sheet.
    for (const section of ['warnings', 'overrides']) {
      const toggle = inspector.getByTestId(`inspector-tab-${section}`);
      if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click();
    }
    await page.evaluate(() => document.fonts.ready);

    for (const [width, height] of [[1366, 425], [390, 540]]) {
      await page.setViewportSize({ width, height });
      await expect(body).toBeVisible();
      const view = (await body.boundingBox())!;
      const headerHeight = (await head.boundingBox())!.height;
      const linkHeight = (await link.boundingBox())!.height;
      const placeLinkAt = async (y: number) => {
        const delta = (await link.boundingBox())!.y - y;
        await body.evaluate((el, dy) => { el.scrollTop += dy; }, delta);
      };
      const underTitle = view.y + (headerHeight - linkHeight) / 2;
      await placeLinkAt(underTitle);
      await head.hover();
      await expect(head).toHaveCSS('position', 'sticky');
      // The link passes behind the hovered title. Only the contents below it should change.
      const pinned = await head.screenshot();
      const firstY = (await link.boundingBox())!.y;
      await body.evaluate((el) => { el.scrollTop -= 16; });
      expect((await link.boundingBox())!.y - firstY).toBeGreaterThan(10);
      expect((await head.screenshot()).equals(pinned), `heading at ${width}px`).toBe(true);

      // Reverse tabbing reveals the focused link between the heading and the scroll cue.
      await link.focus();
      const cue = inspector.getByTestId('dialog-scroll-cue').first();
      for (const y of [underTitle, view.y + view.height - linkHeight - 8]) {
        await page.keyboard.press('Tab');
        await placeLinkAt(y);
        await page.keyboard.press('Shift+Tab');
        await expect(link).toBeFocused();
        const focused = (await link.boundingBox())!;
        expect(focused.y).toBeGreaterThanOrEqual(view.y + headerHeight);
        expect(focused.y + focused.height).toBeLessThanOrEqual((await cue.boundingBox())!.y);
      }
    }
  });

  test('a focused Inspector field stays in view through resizes and keyboard edits but not against a scroll', async ({
    page,
  }) => {
    await openStudio(page, { width: 1024, height: 768 });
    await startTutorialFromWelcome(page);
    await closeTutorialGuide(page);
    await page.getByRole('treeitem', { name: /Chapter II\b/ }).first().click();
    await page.getByTestId('status-inspector-toggle').click();
    const body = page.getByTestId('craft-inspector-body');
    const head = page.getByTestId('inspector-tab-overrides');
    if ((await head.getAttribute('aria-expanded')) !== 'true') await head.click();
    const tracking = page.getByTestId('override-tracking-input');
    /** The field shows in full between its pinned heading and the bottom of the Inspector. */
    const inView = () => tracking.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const port = el.closest('[data-testid="craft-inspector-body"]')!.getBoundingClientRect();
      const pinned = document.querySelector('[data-testid="inspector-tab-overrides"]')!.getBoundingClientRect();
      return r.top >= Math.max(port.top, pinned.bottom) - 1 && r.bottom <= port.bottom + 1 &&
        el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    });
    await page.getByTestId('override-leading-input').click();
    await page.keyboard.press('Tab');
    await expect(tracking).toBeFocused();

    // The dock moves under the canvas and back beside it.
    let value = 0;
    for (const size of [{ width: 760, height: 700 }, { width: 1366, height: 425 }, { width: 1024, height: 768 }]) {
      await page.setViewportSize(size);
      await expect.poll(inView, `${size.width}x${size.height}`).toBe(true);
      await page.keyboard.press('ArrowUp');
      value += 0.005;
      await expect.poll(async () => Number(await tracking.inputValue())).toBeCloseTo(value, 4);
      await expect.poll(inView).toBe(true);
    }

    // A reader who scrolls the field away keeps that position through a resize, until editing it again.
    await page.setViewportSize({ width: 760, height: 700 });
    await expect.poll(inView).toBe(true);
    await expect.poll(() => body.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    await body.hover();
    await page.mouse.wheel(0, -2000);
    await expect.poll(() => body.evaluate((el) => el.scrollTop)).toBe(0);
    await expect.poll(inView).toBe(false);
    await page.setViewportSize({ width: 760, height: 640 });
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    expect(await body.evaluate((el) => el.scrollTop)).toBe(0);
    expect(await inView()).toBe(false);
    await expect(tracking).toBeFocused();
    // A key that edits nothing leaves the Inspector where the reader scrolled it.
    await body.evaluate((el) => { el.scrollTop = 0; });
    await page.keyboard.press('Shift');
    await expectStill(head);
    expect(await body.evaluate((el) => el.scrollTop)).toBe(0);

    // Typing edits the value too, from above the field and from below it.
    const bottom = await body.evaluate((el) => el.scrollHeight - el.clientHeight);
    for (const [top, key] of [[0, 'ArrowUp'], [0, '5'], [bottom, 'Backspace']] as const) {
      await body.evaluate((el, y) => { el.scrollTop = y; }, top);
      await expect.poll(inView, `before ${key}`).toBe(false);
      await page.keyboard.press(key);
      await expect.poll(inView, key).toBe(true);
    }

    // A key the focused control does not use scrolls the Inspector, one step further each time.
    const compile = page.getByTestId('inspector-compile-btn');
    await compile.focus();
    const scrolled = () => body.evaluate((el) => el.scrollTop);
    await page.keyboard.press('Home');
    await expect.poll(scrolled).toBe(0);
    await expectStill(head);
    for (let i = 0, from = 0; i < 3; i++) {
      await page.keyboard.press('ArrowDown');
      await expect.poll(scrolled).toBeGreaterThan(from);
      await expectStill(head);
      from = await scrolled();
    }
    await page.keyboard.press('End');
    await expect.poll(() => body.evaluate((el) => Math.round(el.scrollHeight - el.clientHeight - el.scrollTop))).toBe(0);
    await expectStill(head);
    expect(await body.evaluate((el) => Math.round(el.scrollHeight - el.clientHeight - el.scrollTop))).toBe(0);
  });

  test('a revision with identical page totals needs its own spacing check', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const studio = await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'tails.epub', buildShortTrailingEpub(), 'Short Trailing Study');
    await id('ribbon-compile-book').click();
    await expect(id('spread-toolbar')).toBeVisible();
    await id('status-inspector-toggle').click();
    const leading = id('inspector-max-leading');
    await leading.fill('1');
    await leading.blur();
    const apply = id('inspector-nudge-apply-previewed');
    await id('inspector-nudge-preview').click();
    await expect(apply).toBeVisible();
    const before = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());

    await id('ribbon-tab-impose').click();
    await id('switch-trim-marks').click();
    await expect(apply).toHaveCount(0);
    await expect(id('nudge-preview-summary')).toBeEmpty();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    const after = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    expect(after).toMatchObject({ pages: before.pages, sheets: before.sheets, dryRunSummary: null });

    await id('ribbon-tab-typeset').click();
    await id('inspector-nudge-preview').click();
    await apply.click();
    await expect(id('nudge-preview-summary')).toContainText('Done:');
  });

  for (const locale of ['fr', 'pt-BR']) {
    test(`spacing actions keep their labels and padding at larger text sizes (${locale})`, async ({ page }) => {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((lang) => localStorage.setItem('quire.locale', lang), locale);
      const id = (name: string) => page.getByTestId(name);
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'tails.epub', buildShortTrailingEpub(), 'Short Trailing Study');
      await id('ribbon-compile-book').click();
      await expect(id('spread-toolbar')).toBeVisible();
      await id('status-inspector-toggle').click();
      await id('inspector-max-leading').fill('1');
      await id('inspector-max-leading').blur();
      await page.evaluate(async () => {
        const root = document.documentElement;
        root.style.fontSize = `${parseFloat(getComputedStyle(root).fontSize) * 1.25}px`;
        await document.fonts.ready;
      });

      const buttons = page.getByTestId(/^inspector-nudge-/);
      const links = page.getByTestId(/^trailing-page-/);
      const heights = new Map<number, number>();
      for (const state of ['apply', 'apply-previewed']) {
        if (state === 'apply-previewed') await id('inspector-nudge-preview').click();
        const apply = id(`inspector-nudge-${state}`);
        await expect(apply).toBeEnabled();
        await expect(apply).toHaveAccessibleName(await apply.innerText());
        for (const width of [1366, 390, 340, 321, 320]) {
          await page.setViewportSize({ width, height: 768 });
          await expect(buttons).toHaveText([/\S/, /\S/]);
          await expect(buttons.first()).toBeVisible();
          await expect(buttons.last()).toBeVisible();
          await expectStill(buttons.last());
          const boxes = await buttons.evaluateAll((actions) => actions.map((button) => {
            const box = button.getBoundingClientRect();
            const style = getComputedStyle(button);
            const range = document.createRange();
            range.selectNodeContents(button);
            const ink = range.getBoundingClientRect();
            return {
              height: box.height,
              clearance: Math.min(
                ink.left - box.left - parseFloat(style.paddingLeft),
                box.right - ink.right - parseFloat(style.paddingRight),
                ink.top - box.top,
                box.bottom - ink.bottom,
              ),
            };
          }));
          expect(boxes[0]!.height).toBeCloseTo(boxes[1]!.height);
          if (state === 'apply') heights.set(width, boxes[0]!.height);
          else expect(boxes[0]!.height, `Check at ${width}px`).toBeCloseTo(heights.get(width)!);
          for (const box of boxes) expect(box.clearance, `${width}px ${state}`).toBeGreaterThanOrEqual(0);

          await expect(links.first()).toBeVisible();
          const clipped = await links.evaluateAll((items) => items
            .filter((link) => link.scrollWidth > link.clientWidth)
            .map((link) => link.textContent));
          expect(clipped, `page references at ${width}px ${state}`).toEqual([]);
        }
      }
    });
  }

  // One letter each: a local worker keeps its assets between tests and would ask to overwrite.
  for (const [locale, letter] of [['fr', 'y'], ['de', 'z']]) {
    test(`Inspector rows keep their place when Check reports and a letter note appears (${locale})`, async ({ page }) => {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((lang) => localStorage.setItem('quire.locale', lang), locale);
      const id = (name: string) => page.getByTestId(name);
      await openStudio(page, { width: 1366, height: 1000 });
      await importEpubFromWelcome(page, 'tails.epub', buildShortTrailingEpub(), 'Short Trailing Study');
      await openAssetsFromPalette(page);
      await id('assets-initials-bulk-file').setInputFiles([{ name: `${letter}.png`, mimeType: 'image/png', buffer: SAMPLE_PNG }]);
      await expect(id(`asset-thumb-initials-init-${letter}`)).toBeVisible();
      await page.keyboard.press('Escape');
      // Chapters that start on the next page give a whole page back, so the result has a total.
      await id('ribbon-tab-typeset').click();
      await id('btn-more-typeset-options').click();
      await openOptionsSection(page, 'opener');
      await id('select-chapter-start').click();
      await page.getByRole('option').nth(1).click();
      await page.keyboard.press('Escape');
      await id('ribbon-compile-book').click();
      await expect(id('spread-toolbar')).toBeVisible();
      await id('status-inspector-toggle').click();
      for (const section of ['trailing', 'overrides']) {
        const head = id(`inspector-tab-${section}`);
        if (await head.getAttribute('aria-expanded') !== 'true') await head.click();
      }
      const summary = id('nudge-preview-summary');
      const editor = page.locator('[data-testid^="override-editor-"]');
      const note = id('override-letter-mismatch');
      const heightOf = (el: Locator) => el.evaluate((node) => node.getBoundingClientRect().height);
      const rootPx = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));

      for (const [width, scale, limit] of [[1366, 1, '1'], [1000, 1, '0.95'], [1366, 1.25, '0.9'], [1000, 1.25, '0.85']] as const) {
        await page.setViewportSize({ width, height: 1000 });
        await page.evaluate((px) => { document.documentElement.style.fontSize = `${px}px`; }, rootPx * scale);
        const at = `${width}px at ${scale * 100}%`;
        // A limit of its own retires the last result, so each pass starts with an empty line.
        await id('inspector-max-leading').fill(limit);
        await id('inspector-max-leading').blur();
        await expect(summary).toBeEmpty();
        await expect(note).toHaveCount(0);
        const idle = [await heightOf(summary), await heightOf(editor)];

        await id('inspector-nudge-preview').click();
        await expect(summary).toContainText('→');
        expect(await heightOf(summary), `result, ${at}`).toBeCloseTo(idle[0]!, 0);

        await id('override-dropcap-select').click();
        await page.getByRole('option', { name: new RegExp(`init-${letter}`) }).click();
        await expect(note).toBeVisible();
        expect(await heightOf(editor), `note, ${at}`).toBeCloseTo(idle[1]!, 0);
        const [noteBox, reset] = [(await note.boundingBox())!, (await id('override-reset-btn').boundingBox())!];
        expect(noteBox.x + noteBox.width, `note beside Reset, ${at}`).toBeLessThanOrEqual(reset.x);
        await id('override-dropcap-select').click();
        await page.getByRole('option').first().click();
        await expect(note).toHaveCount(0);
      }
      // The last pass must have wrapped, or the loop never tested a result that needs more room.
      const lines = await summary.evaluate((el) => el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight));
      expect(lines).toBeGreaterThan(2);
    });
  }

  test('Tune on a phone shows the suggested values without opening the keyboard', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'short-trailing.epub', buildShortTrailingEpub(), 'Short Trailing Study');
    await id('ribbon-tab-typeset').click();
    await id('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 45_000 });
    await page.setViewportSize({ width: 390, height: 844 });
    await id('status-inspector-toggle').click();
    const trailing = id('inspector-tab-trailing');
    if (await trailing.getAttribute('aria-expanded') !== 'true') await trailing.click();
    await id('inspector-max-leading').fill('1');
    await id('inspector-max-leading').blur();
    await id('inspector-nudge-preview').click();
    await expect(id('inspector-nudge-apply-previewed')).toBeVisible({ timeout: 45_000 });

    await page.locator('[data-testid^="trailing-tune-"]').first().click();
    await expect.poll(async () => Number(await id('override-leading-input').inputValue())).toBeLessThan(0);
    await expect(id('inspector-tab-overrides')).toBeFocused();
    await expect(id('override-leading-input')).toBeInViewport({ ratio: 1 });
  });

  test('Short Trailing Pages preview breakdown, cached apply, and stale-summary invalidation', async ({
    page,
  }) => {
    const trailingEpub = buildShortTrailingEpub();
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'short-trailing.epub', trailingEpub, 'Short Trailing Study');

    const studio = page.locator('[data-quire-studio]');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    const trailingHead = page.getByTestId('inspector-tab-trailing');
    if ((await trailingHead.getAttribute('aria-expanded')) !== 'true') {
      await trailingHead.click();
    }

    const shortBefore = Number((await studio.getAttribute('data-quire-short-trailing')) ?? '0');
    expect(shortBefore).toBeGreaterThan(0);

    // Raise max leading to 1.0 pt so at least one trailing page resolves cleanly.
    const maxLeading = page.getByTestId('inspector-max-leading');
    for (const [input, action] of [
      [maxLeading, page.getByTestId('inspector-nudge-preview')],
      [page.getByTestId('inspector-max-tracking'), page.getByTestId('inspector-nudge-apply')],
    ]) {
      const field = await input.evaluate((el) => {
        const box = el.parentElement!.getBoundingClientRect();
        return [box.x, box.width];
      });
      const button = (await action.boundingBox())!;
      expect(field).toEqual([button.x, button.width]);
    }
    await maxLeading.fill('1');
    await maxLeading.blur();

    // Preview Nudge shows per-row outcome pills and seeds Tune inside Chapter Overrides.
    await page.getByTestId('inspector-nudge-preview').click();
    const summary = page.getByTestId('nudge-preview-summary');
    await expect(summary).toContainText(/Preview:/, { timeout: 45_000 });
    await expect(page.locator('[data-testid^="trailing-outcome-"]').first()).toBeVisible();
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('0');

    const applyPreviewed = page.getByTestId('inspector-nudge-apply-previewed');
    await expect(applyPreviewed).toBeVisible();
    await expect(page.getByTestId('inspector-nudge-apply')).toHaveCount(0);

    // Clicking Tune on a trailing row seeds the Chapter Override editor with its suggested delta
    // and leaves focus on the first seeded field, so Tab continues from there.
    await page.locator('[data-testid^="trailing-tune-"]').first().click();
    const seededLeading = await page.getByTestId('override-leading-input').inputValue();
    expect(Number(seededLeading)).toBeLessThan(0);
    await expect(page.getByTestId('override-leading-input')).toBeFocused();
    await expect(page.getByTestId('override-leading-input')).toBeInViewport({ ratio: 1 });
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('override-tracking-input')).toBeFocused();

    // Applying a manual override on a compiled book keeps the book compiled instead of dropping back to Preview.
    await page.getByTestId('override-apply-btn').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('1');

    // Clear the manual override (still compiled!), then run Preview -> Apply.
    await page.getByTestId('override-clear-all-btn').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('0');

    await page.getByTestId('inspector-nudge-preview').click();
    await expect(applyPreviewed).toBeVisible({ timeout: 45_000 });
    await applyPreviewed.click();

    await expect(summary).toContainText(/Done:/, { timeout: 45_000 });
    const shortAfter = Number((await studio.getAttribute('data-quire-short-trailing')) ?? '999');
    expect(shortAfter).toBeLessThan(shortBefore);
    await expect(page.getByTestId('inspector-tab-overrides')).not.toContainText('0');

    // Changing body font size and recompiling invalidates the stale Applied summary cleanly.
    const sizeInput = page.getByRole('textbox', { name: 'Size (pt)', exact: true });
    await sizeInput.fill('12');
    await sizeInput.blur();
    await page.getByTestId('ribbon-compile-book').click();
    // The compile starts once the size edit has reached the engine, which on a server takes a
    // moment, and until then the state still reads the last compile's ready. Compile Book turns
    // disabled once this compile runs or is done, so wait for that before waiting for ready.
    await expect(page.getByTestId('ribbon-compile-book')).toBeDisabled({ timeout: 45_000 });
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(page.getByTestId('craft-inspector')).not.toContainText(/Done:/);

    // Test Print shows blank versos explicitly rather than silently skipping them.
    await page.getByTestId('craft-inspector-close').click();
    await page.getByTestId('btn-next-spread').click();
    await page.getByTestId('btn-open-test-print').click();
    const testPrint = page.getByTestId('test-print-dialog');
    await expect(testPrint).toBeVisible();
    await expect(page.getByTestId('test-print-pick-p2')).toContainText('(blank)');
    await expect(page.getByTestId('test-print-blank-note')).toBeVisible();
    await page.getByTestId('test-print-pick-p3').click();
    await expect(page.getByTestId('test-print-blank-note')).toBeHidden();
    await testPrint.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(testPrint).toBeHidden();

    // At 760x700 with docked LeftPane, CanvasPill collapses text labels so Customize Page and Test Print stay inside the viewport.
    await page.getByTestId('btn-prev-spread').click();
    await page.setViewportSize({ width: 760, height: 700 });
    // The layout settles after the resize, so the edges are read until it has.
    const rightEdge = async (testId: string) => {
      const box = await page.getByTestId(testId).boundingBox();
      return box ? box.x + box.width : Number.POSITIVE_INFINITY;
    };
    await expect.poll(() => rightEdge('btn-customize-special-page')).toBeLessThanOrEqual(760);
    await expect.poll(() => rightEdge('btn-open-test-print')).toBeLessThanOrEqual(760);
  });

  for (const viewport of [
    { width: 1366, height: 768 },
    { width: 390, height: 844 },
  ]) {
    test(`a notice raised inside Craft Assets sits in its footer row beside Close and is dismissable at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openStudio(page, viewport);
      await openAssetsFromPalette(page);
      const assetsDialog = page.getByTestId('assets-dialog');
      await expect(assetsDialog).toBeVisible();
      const dialogBefore = await assetsDialog.boundingBox();

      await page.getByTestId('assets-font-file').setInputFiles({
        name: 'Broken.ttf',
        mimeType: 'font/ttf',
        buffer: Buffer.from('not a font', 'utf8'),
      });
      const alert = page.getByTestId('toast-danger');
      await expect(alert).toBeVisible({ timeout: 15_000 });
      await alert.hover();

      // A compact footer can show a summary. The full error remains available to assistive technology.
      await expect(page.getByTestId('toast-stack')).toHaveAttribute('data-q-toast-docked', '');
      const lastToast = await page.locator('[data-quire-studio]').getAttribute('data-quire-last-toast');
      expect(lastToast).toContain('Broken.ttf');
      expect(await alert.ariaSnapshot()).toContain(lastToast);

      // Measure the whole notice in the footer's free stretch once its entrance has finished.
      await alert.evaluate((el) => Promise.all(el.getAnimations().map((a) => a.finished)));
      await expect(alert).toBeInViewport({ ratio: 1 });
      const row = assetsDialog.locator('[data-q-dialog-footer]');
      const closeButton = row.getByRole('button', { name: 'Close', exact: true });
      const notice = (await alert.boundingBox())!;
      const footer = (await row.boundingBox())!;
      const close = (await closeButton.boundingBox())!;
      expect(notice.y).toBeGreaterThanOrEqual(footer.y);
      expect(notice.y + notice.height).toBeLessThanOrEqual(footer.y + footer.height);
      expect(notice.x).toBeGreaterThanOrEqual(footer.x);
      expect(notice.x + notice.width).toBeLessThanOrEqual(close.x);
      expect(notice.x + notice.width).toBeLessThanOrEqual(viewport.width);
      expect(await assetsDialog.boundingBox()).toEqual(dialogBefore);
      // Resting on the notice opens its tip over the footer. Audit the notice without it.
      await page.mouse.move(0, 0);
      await expect(page.getByTestId('hover-tooltip')).toHaveCount(0);
      await expect(alert).toBeVisible();
      const overlaps = await page.evaluate(
        () =>
          (
            window as unknown as {
              __quireAgent: { auditLayout(): { overlayOverlaps: Array<{ target: string }> } };
            }
          ).__quireAgent.auditLayout().overlayOverlaps,
      );
      expect(overlaps.filter((o) => o.target === 'footer')).toEqual([]);

      // Both the dialog and the notice must still receive pointer input while sharing the row.
      await closeButton.click({ trial: true });
      await alert.getByTestId('toast-action-danger').click({ trial: true });
      await alert.getByRole('button', { name: 'Dismiss notification' }).click();
      await expect(alert).toBeHidden();
      await expect(assetsDialog).toBeVisible();
    });
  }
});

test('Quick Find sends keys to the latest field even before the next frame', async ({ page }) => {
  await openStudio(page);
  const id = (key: string) => page.getByTestId(key);
  const editor = id('block-editor-1-0');
  const find = id('input-find-text');
  const replace = id('input-replace-text');
  await id('input-import-file').setInputFiles({
    name: 'focus.md', mimeType: 'text/markdown', buffer: Buffer.from('# One\n\nFirst\n'),
  });
  await id('tree-node-1').click();
  await id('view-mode-edit').click();
  await id('edit-block-1-0').waitFor();
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  await id('edit-block-1-0').press('Enter');
  await expect(editor).toBeFocused();
  await page.keyboard.press('Control+f');
  await page.keyboard.type('needle');
  await expect(find).toHaveValue('needle');
  await expect(editor).toHaveValue('First');
  await replace.focus();
  await page.clock.runFor(32);
  await page.keyboard.type('pin');
  await expect(replace).toHaveValue('pin');
  await expect(find).toHaveValue('needle');

  await id('btn-quick-find-close').press('Enter');
  await editor.press('Control+a');
  await id('block-fmt-b-1-0').press('Enter');
  await page.keyboard.press('Control+f');
  await page.clock.runFor(32);
  await expect(find).toBeFocused();
  await expect(editor).toHaveValue('<b>First</b>');
  await page.clock.resume();
});

test('Quick Find waits for a locked editor and yields to newer focus or dismissal', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await id('input-import-file').setInputFiles({
    name: 'focus.md', mimeType: 'text/markdown', buffer: Buffer.from('# One\n\nFirst\n'),
  });
  await id('view-mode-edit').click();
  const paragraph = id('block-prose-1-0');
  await paragraph.click();
  const editor = id('block-editor-1-0');
  await editor.fill('Second');
  await editor.press('Control+Enter');
  await expect(paragraph).toHaveText('Second');
  const find = id('input-find-text');
  const text = id('text-edit-view');
  const opener = id('view-mode-edit');
  const next = id('ribbon-find-replace');
  for (const action of ['move', 'return', 'dismiss', 'keep']) {
    await whilePending(page, 'undo', () => id('btn-undo').click(), async () => {
      await expect(text).toHaveAttribute('inert', '');
      await opener.click();
      await page.keyboard.press('Control+f');
      await expect(find).toBeVisible();
      if (action === 'move' || action === 'return') await next.focus();
      if (action === 'return') await opener.focus();
      if (action === 'dismiss') await page.keyboard.press('Escape');
    });
    await expect(text).not.toHaveAttribute('inert');
    await expect(paragraph).toHaveText('First');
    if (action === 'keep') break;
    if (action !== 'dismiss') {
      await expect(action === 'move' ? next : opener).toBeFocused();
      await page.keyboard.press('Escape');
    }
    await expect(find).toBeHidden();
    await id('btn-redo').click();
    await expect(paragraph).toHaveText('Second');
  }
  await expect(find).toBeFocused();
  await page.keyboard.type('Fir');
  await expect(find).toHaveValue('Fir');
  await expect(paragraph).toHaveText('First');
});

test('Quick Find and Review keep Unicode filters reversible and apply only the marked text', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await id('input-import-file').setInputFiles({
    name: 'words.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from('# Words\n\nकिक कि\n\n> 📚 Φ**ΩΣ** και φως.\n'),
  });
  await id('tree-node-1').click();
  await id('view-mode-edit').click();
  const quote = id('text-edit-view').locator('blockquote');
  await expect(quote).toHaveText('📚 ΦΩΣ και φως.');
  await page.keyboard.press('Control+f');
  const find = id('input-find-text');
  const count = id('quick-find-count');
  await find.fill('ΦΩΣ');
  await id('find-whole-word').click();
  await expect(count).toHaveText('1 of 1');
  await find.fill('\u093f');
  await expect(count).toHaveText('0 of 0');
  await id('find-whole-word').click();
  await expect(count).toHaveText('1 of 2');

  await find.fill('ΦΩΣ');
  await expect(count).toHaveText('1 of 1');
  await id('find-case-sensitive').click();
  await expect(count).toHaveText('1 of 2');
  await id('input-replace-text').fill('ink');
  await id('btn-quick-find-review').click();
  await expect(quote).toHaveText('📚 ΦΩΣ και φως.');
  await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
  await expect(quote).toHaveText('📚 ink και ink.');
  await id('edit-occ-check-1-1-1').click();
  await expect(quote).toHaveText('📚 ink και φως.');
  await id('btn-replace-apply').click();
  await expect(id('btn-undo')).toBeEnabled();
  await id('btn-edit-review-close').click();
  await expect(quote).toHaveText('📚 ink και φως.');
  await id('btn-undo').click();
  await expect(quote).toHaveText('📚 ΦΩΣ και φως.');
  await expect(quote.locator('strong')).toHaveText('ΩΣ');
});

test('Quick Find reveals each match through sparse windows and keeps manual scrolling during replacement typing', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const positions = [93, 365, 471];
  const body = Array.from({ length: positions.at(-1)! + 1 }, (_, index) =>
    positions.includes(index) ? `> Passage ${index} · São Tomé` : `Folio ${index}`,
  );
  await id('input-import-file').setInputFiles({
    name: 'passages.md', mimeType: 'text/markdown',
    buffer: Buffer.from(['# Crossing', ...body, '# Crossing', 'Another São Tomé'].join('\n\n')),
  });
  await id('view-mode-edit').click();
  const stage = id('text-edit-scroll');
  await id('btn-load-more-blocks').waitFor();
  const draft = id('block-editor-1-0');
  await id('edit-block-1-0').press('Enter');
  await draft.fill('Unsaved folio');
  await page.keyboard.press('Control+f');
  const find = id('input-find-text');
  const replace = id('btn-quick-find-replace-one');
  const current = stage.locator('mark[aria-current=true]');
  const expectCurrent = async (index: number) => {
    await expect(id(`block-card-1-${index}`).locator('mark[aria-current=true]')).toBeInViewport({ ratio: 1 });
    await expect(current).toHaveText('São Tomé');
    await expect(replace).toBeEnabled();
  };
  await find.fill('São Tomé');
  await expectCurrent(positions[0]);
  await expect(find).toBeFocused();
  await stage.evaluate((el) => el.scrollTo(0, 0));
  await expect(current).not.toBeInViewport();
  await id('input-replace-text').fill('Ponte');
  await expect(id('btn-quick-find-replace-all')).toBeEnabled();
  await expect(id('input-replace-text')).toBeFocused();
  await expect(current).not.toBeInViewport();
  await replace.press('Enter');
  await expectCurrent(positions[0]);
  await expect(replace).toBeFocused();
  await find.press('Enter');
  for (const [step, index] of [...positions.slice(1), positions[0]].entries()) {
    await expectCurrent(index);
    if (step === 0) {
      await id('quick-find-drafts-jump').click();
      await expect(draft).toBeInViewport();
      await expect(current).toHaveCount(0);
      await replace.press('Enter');
      await expectCurrent(index);
      await expect(replace).toBeFocused();
    }
    await replace.click();
    await expect(id('quick-find-count')).toHaveText(new RegExp(`of ${positions.length - step}$`));
  }
  await expect(id('quick-find-count')).toHaveText('0 of 1');
  await expect(replace).toBeDisabled();
  await expect(find).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(id('tree-node-2')).toHaveAttribute('aria-selected', 'true');
  await expect(current).toBeInViewport();
  await id('quick-find-drafts-jump').click();
  await expect(draft).toHaveValue('Unsaved folio');
});

test.describe('Quick Find in a short touch editor', () => {
  test.use({ hasTouch: true });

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
    const find = id('input-find-text');
    const mark = stage.locator('mark[aria-current=true]').first();
    await find.fill('São Tomé');
    await expect(id('btn-quick-find-replace-one')).toBeEnabled();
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
    await expect(id('btn-quick-find-replace-one')).toBeEnabled();
    expect(await mark.evaluate((el) => {
      const [line] = el.getClientRects();
      const x = line.left + line.width / 2;
      return [line.top + 1, line.bottom - 1].every((y) => el.contains(document.elementFromPoint(x, y)));
    })).toBe(true);
  });
});

test('Quick Find skips newly inserted matches when continuing single replacements', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  const words = ['one', 'two', 'three'];
  const replacement = '📚 port to port';
  const title = 'Harbours and crossings '.repeat(14) + 'Azores';
  await id('input-import-file').setInputFiles({
    name: 'harbours.md', mimeType: 'text/markdown',
    buffer: Buffer.from(`# ${title}\n\n` + words.map((word) => `📚 ${word} port.`).join(' ')),
  });
  await id('view-mode-edit').click();
  const paragraph = id('block-prose-1-0');
  await paragraph.waitFor();
  await page.keyboard.press('Control+f');
  await id('input-find-text').fill('port');
  await id('input-replace-text').fill(replacement);
  const matches = paragraph.locator('mark');
  await expect(matches).toHaveCount(words.length);
  await matches.nth(1).click();
  const replace = id('btn-quick-find-replace-one');
  for (const [step, word] of [words[1], words[2], words[0]].entries()) {
    await expect(paragraph.locator('mark[aria-current=true]')).toBeVisible();
    await expect.poll(() => paragraph.locator('mark[aria-current=true]').evaluate(
      (mark, label) => mark.previousSibling?.textContent?.trim().endsWith(label), word,
    )).toBe(true);
    await replace.click();
    await expect(paragraph).toContainText(`${word} ${replacement}.`);
    if (step + 1 < words.length) await expect(replace).toBeFocused();
  }
  await expect(matches).toHaveCount(2 * words.length);
  await expect(replace).toBeDisabled();
  await id('btn-quick-find-next').click();
  await expect(replace).toBeEnabled();

  const heading = id('text-edit-view').getByRole('heading', { name: title });
  await id('input-replace-text').fill('Cape');
  await id('find-include-titles').click();
  await id('input-find-text').fill('Azores');
  await expect(heading.locator('mark[aria-current=true]')).toBeInViewport();
  await expect(heading).not.toHaveCSS('text-overflow', 'ellipsis');
  await id('input-find-text').fill('port');
  await expect(heading).toHaveJSProperty('scrollLeft', 0);
});

test('Quick Find walks the displayed count in both directions and respects chapter scope', async ({
  page,
}) => {
  await openStudio(page);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'thread.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from([
      '# Paper', 'White paper.',
      '# First', 'Red thread.', 'More thread.',
      '# Second', 'A thread.',
      '# Blank', 'A needle.',
      '# Last', 'One thread and another thread.',
    ].join('\n\n')),
  });
  await page.getByTestId('view-mode-edit').click();
  await page.getByTestId('text-edit-view').waitFor();
  await page.keyboard.press('Control+f');
  const find = page.getByTestId('input-find-text');
  const count = page.getByTestId('quick-find-count');
  await find.fill('thread');
  await expect(count).toHaveText('0 of 5');
  await page.getByTestId('btn-quick-find-next').click();
  await expect(count).toHaveText('1 of 5');
  for (const [key, ordinal, chapter] of [
    ['Shift+Enter', 5, 'Last'],
    ['Shift+Enter', 4, 'Last'],
    ['Shift+Enter', 3, 'Second'],
    ['Enter', 4, 'Last'],
    ['Enter', 5, 'Last'],
    ['Enter', 1, 'First'],
  ] as const) {
    await find.press(key);
    await expect(count).toHaveText(`${ordinal} of 5`);
    await expect(page.getByTestId('text-edit-view').getByRole('heading', { name: chapter, exact: true })).toBeVisible();
  }
  await page.getByTestId('find-scope-current').click();
  await expect(count).toHaveText('1 of 2');
  await page.getByTestId('btn-quick-find-prev').click();
  await expect(count).toHaveText('2 of 2');
  await page.getByTestId('input-replace-text').fill('cord');
  await page.getByTestId('btn-quick-find-replace-one').click();
  await expect(count).toHaveText('1 of 1');
  await expect(page.getByTestId('text-edit-view')).toContainText('More cord.');
});

test('a part title cannot silently expand Current chapter to its children', async ({ page }) => {
  await openStudio(page);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'parts.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from([
      '# Part One...', '## Alpha...', 'Paper...', '## Beta', 'Thread...',
      '# Part Two...', '## Delta', 'Cloth...', '## Theta', 'Ink...',
    ].join('\n\n')),
  });
  await page.getByTestId('view-mode-edit').click();
  await page.getByTestId('text-edit-view').waitFor();
  await page.keyboard.press('Control+f');
  const find = page.getByTestId('input-find-text');
  const count = page.getByTestId('quick-find-count');
  const scope = page.getByTestId('find-scope-current');
  await find.fill('...');
  await page.getByTestId('find-include-titles').click();
  await expect(count).toHaveText('2 of 7');
  await find.press('Shift+Enter');
  await expect(count).toHaveText('1 of 7');
  await expect(scope).toBeDisabled();
  await find.press('Enter');
  await expect(count).toHaveText('2 of 7');
  await scope.click();
  await expect(count).toHaveText('1 of 2');
});

test.describe('Bulk text scope', () => {
  test.use({ hasTouch: true });

  test.beforeEach(async ({ page }) => {
    const studio = await openStudio(page);
    const id = (name: string) => page.getByTestId(name);
    await id('input-import-file').setInputFiles({
      name: 'books.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(['One', 'Hidden', 'Three', 'Four', 'Five']
        .map((title) => `# ${title}\n\nThe harbour. "${title}..."`).join('\n\n')),
    });
    await id('toggle-exclude-2').click();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await id('tree-node-4').click();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await id('ribbon-tab-structure').click();
    await id('ribbon-split-here').click();
    await expect(id('book-folder-2')).toBeVisible();
    await id('tree-node-1').click();
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    await dismissVisibleNotices(page);
  });

  test('Quick Find and Review use the printed chapter IDs and undo the entire selection once', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const count = id('quick-find-count');
    await id('ribbon-tab-edit').click();
    await id('ribbon-find-replace').click();
    await id('input-find-text').fill('harbour');
    await id('input-replace-text').fill('harbor');
    await expect(count).toHaveText('1 of 5');
    await expect(id('quick-find-bar')).toContainText('Includes text excluded from print');
    await id('edit-scope-book').click();
    await expect(count).toHaveText('1 of 2');
    await id('btn-quick-find-next').click();
    await expect(count).toHaveText('2 of 2');
    await expect(id('text-edit-view')).toContainText('Three');
    await id('btn-quick-find-replace-all').click();
    await expect(count).toHaveText('0 of 0');
    await id('edit-scope-manuscript').click();
    await expect(count).toHaveText('0 of 3');
    await id('btn-undo').click();
    await expect(count).toHaveText('3 of 5');

    await id('tree-node-4').click();
    await expect(id('edit-scope-book')).toHaveText('Book 2');
    await id('edit-scope-book').click();
    await id('btn-quick-find-review').click();
    await expect(id('edit-group-4')).toBeVisible();
    await expect(id('edit-group-5')).toBeVisible();
    await expect(id('edit-totals')).toContainText('2 changes');
    // Both targets start with chapter four. Stop the debounce before a new scan can cover a stale one.
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await id('find-scope-current').click();
    await expect(id('btn-replace-apply')).toBeDisabled();
    await page.clock.resume();
    await expect(id('edit-totals')).toContainText('1 change');
    await expect(id('edit-group-5')).toHaveCount(0);
    await id('edit-scope-manuscript').click();
    await expect(id('edit-group-2')).toContainText('Excluded');
    await expect(id('edit-totals')).toContainText('5 changes');

    // Even with skipped and excluded matches the short dock keeps the remaining action in view.
    await page.setViewportSize({ width: 480, height: 320 });
    await page.locator('[data-testid^="edit-occ-check-"]').first().click();
    await expect(id('btn-replace-apply')).toHaveText('Apply 4 changes');
    await expect(id('btn-replace-apply')).toBeInViewport({ ratio: 0.99 });
  });

  test('a rule name selects exactly that rule for the phone preview and Apply', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.setViewportSize({ width: 390, height: 844 });
    await id('ribbon-tab-edit').click();
    await id('ribbon-smart-typography').click();
    const apply = id('btn-smart-apply');
    await expect(apply).toHaveText('Apply 15 changes');
    await id('edit-scope-book').click();
    await expect(apply).toHaveText('Apply 6 changes');
    await id('btn-edit-open-rules').click();
    await id('smart-rule-filter-ellipsis').click();
    await expect(id('smart-rule-double_quotes')).not.toBeChecked();
    await expect(apply).toHaveText('Apply 2 changes');
    await id('smart-rule-all').getByRole('checkbox').click();
    await expect(apply).toHaveText('Apply 6 changes');
    await id('smart-rule-filter-ellipsis').click();
    await page.keyboard.press('Escape');
    await expect(id('edit-totals')).toContainText('2 changes');
    await expect(id('edit-group-2')).toHaveCount(0);
    await apply.click();
    await expect(apply).toBeDisabled();
    await id('btn-edit-review-close').click();
    await expect(id('text-edit-view')).toContainText('"One…"');
    await id('btn-undo').click();
    await expect(id('text-edit-view')).toContainText('"One..."');
  });
});
