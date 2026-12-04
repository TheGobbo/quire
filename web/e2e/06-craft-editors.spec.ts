import { expect, test } from './test';
import {
  buildRenamedTestFontTtf,
  buildSampleEpub,
  buildSampleFontZip,
  buildSamplePng,
  buildShortTrailingEpub,
} from './fixtures';
import { importEpubFromWelcome, openStudio } from './helpers';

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
  test('bulk A–Z initials with overwrite confirmation, per-chapter overrides, and visual node pickers', async ({
    page,
  }) => {
    await page.goto('/studio');

    // 1. Bulk A–Z Woodcut Initials Upload + Overwrite Confirmation (Skip Existing & Replace)
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(page.getByTestId('assets-dialog')).toBeVisible();

    await page.getByTestId('assets-initials-bulk-file').setInputFiles([
      { name: 'A.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
      { name: 'dropcap_B.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
    ]);
    await expect(page.getByTestId('assets-dialog')).toContainText('init-a');
    await expect(page.getByTestId('assets-dialog')).toContainText('init-b');
    // Option 1 P2: verify uploaded woodcut initials render live thumbnails even before a book is open
    await expect(page.getByTestId('asset-thumb-initials-init-a')).toBeVisible();
    await expect(page.getByTestId('asset-thumb-initials-init-b')).toBeVisible();

    // Mixed batch (1 existing + 1 new) prompts overwrite confirmation with Skip Existing option
    await page.getByTestId('assets-initials-bulk-file').setInputFiles([
      { name: 'init-a.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
      { name: 'C_ornate.png', mimeType: 'image/png', buffer: SAMPLE_PNG },
    ]);
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeVisible();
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
    await page.getByTestId('input-import-epub').setInputFiles({
      name: 'craft-editors-test.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Bindery Chronicles');

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await page.getByTestId('inspector-tab-overrides').click();
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(0)');

    await page.getByTestId('override-leading-delta').fill('0.25');
    await page.getByTestId('override-leading-delta').blur();
    await page.getByTestId('override-tracking-em').fill('-0.01');
    await page.getByTestId('override-tracking-em').blur();
    await page.getByTestId('override-drop-cap').click();
    await page.getByRole('option', { name: /init-a/ }).click();
    // Chapter starts with a different letter than 'A' -> inline mismatch notice appears
    await expect(page.getByTestId('override-opening-letter')).toBeVisible();
    await page.getByTestId('override-apply-btn').click();

    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(1)');
    const firstOverrideRow = page.locator('[data-testid^="override-row-"]').first();
    await expect(firstOverrideRow).toContainText('leading +0.25 pt');
    await expect(firstOverrideRow).toContainText('tracking -0.010 em');
    await expect(firstOverrideRow).toContainText('initial init-a');

    // Compile volume to verify override + per-chapter woodcut drop_cap_asset validates & compiles cleanly
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-compile-state',
      'ready',
      { timeout: 40_000 },
    );

    // P1 #6 regression: deleting an in-use initial warns, cleanly unlinks from typography, and keeps compile green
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

    // Delete individual override cleanly
    await page.locator('[data-testid^="override-delete-"]').first().click();
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(0)');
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
    // Option 1 P2: newly created container auto-expands so nested chapters are immediately visible
    await expect(page.getByTestId('left-pane')).toContainText('Chapter 1');

    // Settings → Memory & Performance switcher + hover-tip hints work cleanly
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-memory-profile')).toBeVisible();
    await expect(page.getByTestId('settings-memory-hint')).toHaveCount(0);
    const lowMemBtn = page.getByTestId('memory-profile-low');
    await lowMemBtn.hover();
    await expect(page.getByTestId('hover-tooltip')).toContainText('500 pp/book', { timeout: 2_000 });
    await lowMemBtn.click();
    await page.getByTestId('memory-profile-balanced').click();
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();

    // 4. Explicit Splits Visual Node Picker + author_line + gapped-split round-trip persistence (P0 regression)
    await page.getByTestId('ribbon-explicit-splits').click();
    await expect(page.getByTestId('explicit-splits-dialog')).toBeVisible();
    await expect(page.getByTestId('split-author-0')).toBeVisible();
    await page.getByTestId('split-author-0').fill('Clara Vellum, Ed.');

    // Untick Chapter 2 in Book #1 to test gapped split preservation on reopen
    const vol1Checkboxes = page.locator('[data-testid^="split-node-0-"]');
    await vol1Checkboxes.nth(1).click();

    await page.getByTestId('btn-add-split-volume').click();
    // Newly added empty Book #2 disables Apply until chapters are assigned
    await expect(page.getByTestId('splits-validation-error')).toBeVisible();
    await expect(page.getByTestId('confirm-explicit-splits')).toBeDisabled();

    // Move Chapter 4 into Book #2 (Book #1 has gapped [Ch 1, Ch 3], Book #2 has [Ch 4])
    const vol2Checkboxes = page.locator('[data-testid^="split-node-1-"]');
    await vol2Checkboxes.nth(3).click();
    await expect(page.getByTestId('splits-validation-error')).toBeHidden();
    await expect(page.getByTestId('confirm-explicit-splits')).toBeEnabled();

    await page.getByTestId('confirm-explicit-splits').click();
    await expect(page.getByTestId('explicit-splits-dialog')).toBeHidden();

    // Reopen Explicit Splits and verify BOTH custom author_line AND excluded Chapter 2 stay intact!
    await page.getByTestId('ribbon-explicit-splits').click();
    await expect(page.getByTestId('explicit-splits-dialog')).toBeVisible();
    await expect(page.getByTestId('split-author-0')).toHaveValue('Clara Vellum, Ed.');
    await expect(page.locator('[data-testid^="split-node-0-"]').nth(1)).not.toBeChecked();
    await page.getByTestId('explicit-splits-dialog').getByRole('button', { name: 'Cancel' }).click();

    // P1 #7 regression: Chapter Overrides dropdown on Vol 1 only lists Vol 1 chapters (not Ch 4 from Vol 2)
    await page.getByTestId('status-inspector-toggle').click();
    await page.getByTestId('inspector-tab-overrides').click();
    await page.getByTestId('override-chapter-select').click();
    await expect(page.getByRole('option', { name: /Chapter 1/ })).toBeVisible();
    await expect(page.getByRole('option', { name: /Chapter 4/ })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await page.getByTestId('status-inspector-toggle').click();

    // Verify 2 physical volumes exist
    await page.getByTestId('left-tab-physical').click();
    await expect(page.getByTestId('volume-card-1')).toBeVisible();
    await expect(page.getByTestId('volume-card-2')).toBeVisible();
  });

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

    // One checkbox per rule that has changes, each with its count.
    for (const rule of ['ellipsis', 'dashes', 'double_quotes'] as const) {
      const box = smart.getByTestId(`smart-rule-${rule}`);
      await expect(box).toBeChecked();
      await expect(box.locator('xpath=ancestor::div[1]')).toContainText(/\d+/);
    }
    const allRules = await totalOf(smart);
    expect(allRules).toBeGreaterThan(2_000);

    // Every chapter has its own group; the last one opens and loads its cards.
    expect(await groupToggles(smart).count()).toBeGreaterThanOrEqual(230);
    const lastGroup = groupToggles(smart).last();
    await lastGroup.scrollIntoViewIfNeeded();
    await expect(lastGroup).toContainText('Chapter 230');
    await expect(lastGroup).toHaveAttribute('aria-expanded', 'false');
    await lastGroup.click();
    await expect(lastGroup).toHaveAttribute('aria-expanded', 'true');
    const lastNodeId = (await lastGroup.getAttribute('data-testid'))!.replace('edit-group-', '');
    await expect(smart.locator(`[data-testid^="diff-card-${lastNodeId}-"]`).first()).toBeVisible({
      timeout: 30_000,
    });

    // Unticking a rule lowers the total; ticking it again restores it.
    await smart.getByTestId('smart-rule-double_quotes').click();
    await expect(smart.getByTestId('smart-rule-double_quotes')).not.toBeChecked();
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBeLessThan(allRules);
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBeGreaterThan(0);
    await smart.getByTestId('smart-rule-double_quotes').click();
    await expect.poll(() => totalOf(smart), { timeout: 30_000 }).toBe(allRules);

    // Find & Replace groups its matches the same way.
    await page.getByTestId('ribbon-find-replace').click();
    const find = page.getByTestId('find-replace-dialog');
    await expect(find).toBeVisible();
    await find.getByTestId('input-find-text').fill('craftsperson');
    await expect.poll(() => totalOf(find), { timeout: 30_000 }).toBe(460);
    expect(await groupToggles(find).count()).toBe(230);
    await expect(groupToggles(find).last()).toContainText('Chapter 230');
    await expect(groupToggles(find).last()).toContainText('2 changes');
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

    // Apply Find & Replace -> block 85 refreshes live again without losing loaded blocks.
    await page.getByTestId('ribbon-find-replace').click();
    const find = page.getByTestId('find-replace-dialog');
    await expect(find).toBeVisible();
    await find.getByTestId('input-find-text').fill('craftsperson');
    await find.getByTestId('input-replace-text').fill('bookbinder');
    await expect(find.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 20_000 });
    await find.getByTestId('btn-replace-apply').click();
    await expect(find).toBeHidden({ timeout: 20_000 });

    await expect(lateBlock).toContainText(/bookbinder/, { timeout: 15_000 });
    await expect(lateBlock).not.toContainText(/craftsperson/);
  });

  test('Google Fonts link, font .zip archive upload with conflict prompt, and vertically resizable Craft Inspector', async ({
    page,
  }) => {
    const uniquePrefix = `ZipFont${Date.now().toString(36)}`;
    const fontZip = buildSampleFontZip(uniquePrefix);

    await openStudio(page, { width: 1366, height: 860 });

    // 1. Craft Assets & Fonts: Google Fonts link + direct .zip extraction + conflict overwrite + cleanup
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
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

    // 2. Vertically resizable Craft Inspector via drag handle
    await page.getByTestId('status-inspector-toggle').click();
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();

    const beforeBox = (await inspector.boundingBox())!;
    const handle = page.getByRole('separator', { name: 'Resize Craft Inspector' });
    await expect(handle).toBeVisible();
    const handleBox = (await handle.boundingBox())!;
    await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
    await page.mouse.down();
    await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y - 90, { steps: 6 });
    await page.mouse.up();

    const afterBox = (await inspector.boundingBox())!;
    expect(afterBox.height).toBeGreaterThan(beforeBox.height + 50);

    // Dragging back down shrinks it cleanly and layout audit stays clean.
    const handleBox2 = (await handle.boundingBox())!;
    await page.mouse.move(handleBox2.x + handleBox2.width / 2, handleBox2.y + handleBox2.height / 2);
    await page.mouse.down();
    await page.mouse.move(handleBox2.x + handleBox2.width / 2, handleBox2.y + 70, { steps: 6 });
    await page.mouse.up();
    const afterShrink = (await inspector.boundingBox())!;
    expect(afterShrink.height).toBeLessThan(afterBox.height - 40);

    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.runtimeErrors).toEqual([]);
    expect(audit.horizontalOverflows).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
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
    await page.getByTestId('inspector-tab-trailing').click();

    const shortBefore = Number((await studio.getAttribute('data-quire-short-trailing')) ?? '0');
    expect(shortBefore).toBeGreaterThan(0);

    // Raise max leading to 1.0 pt so at least one trailing page resolves cleanly.
    const maxLeading = page
      .getByTestId('craft-inspector')
      .getByRole('textbox', { name: 'Max leading Δ (pt)', exact: true });
    await maxLeading.fill('1');
    await maxLeading.blur();

    // Preview Nudge shows structured per-chapter action list, hides duplicate toolbar Apply, and seeds Tune.
    await page.getByTestId('inspector-nudge-preview').click();
    const summary = page.getByTestId('nudge-preview-summary');
    await expect(summary).toBeVisible({ timeout: 45_000 });
    await expect(summary).toContainText(/Dry-run:/);
    await expect(page.getByTestId('nudge-action-list')).toBeVisible();
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(0)');

    const applyPreviewed = page.getByTestId('inspector-nudge-apply-previewed');
    await expect(applyPreviewed).toBeVisible();
    await expect(page.getByTestId('inspector-nudge-apply')).toBeHidden();

    // Clicking Tune on a previewed nudge row seeds the Chapter Override editor with its suggested delta.
    await page.locator('[data-testid^="nudge-action-tune-"]').first().click();
    const seededLeading = await page.getByTestId('override-leading-delta').inputValue();
    expect(Number(seededLeading)).toBeLessThan(0);

    // Applying a manual override on a compiled book keeps the book compiled instead of dropping back to Preview.
    await page.getByTestId('override-apply-btn').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(1)');

    // Return to Short Trailing Pages, clear the manual override (still compiled!), then run Preview -> Apply.
    await page.getByTestId('inspector-tab-trailing').click();
    await page.getByTestId('inspector-clear-overrides').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(page.getByTestId('inspector-tab-overrides')).toContainText('(0)');

    await page.getByTestId('inspector-nudge-preview').click();
    await expect(applyPreviewed).toBeVisible({ timeout: 45_000 });
    await applyPreviewed.click();

    await expect(summary).toContainText(/Applied:/, { timeout: 45_000 });
    const shortAfter = Number((await studio.getAttribute('data-quire-short-trailing')) ?? '999');
    expect(shortAfter).toBeLessThan(shortBefore);
    await expect(page.getByTestId('inspector-tab-overrides')).not.toContainText('(0)');

    // Changing body font size and recompiling invalidates the stale Applied summary cleanly.
    const sizeInput = page.getByRole('textbox', { name: 'Size (pt)', exact: true });
    await sizeInput.fill('12');
    await sizeInput.blur();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', {
      timeout: 45_000,
    });
    await expect(summary).toBeHidden();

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
    const customizeBox = await page.getByTestId('btn-customize-special-page').boundingBox();
    const testPrintBox = await page.getByTestId('btn-open-test-print').boundingBox();
    expect(customizeBox && testPrintBox).toBeTruthy();
    expect(customizeBox!.x + customizeBox!.width).toBeLessThanOrEqual(760);
    expect(testPrintBox!.x + testPrintBox!.width).toBeLessThanOrEqual(760);
  });

  for (const viewport of [
    { width: 1366, height: 768 },
    { width: 390, height: 844 },
  ]) {
    test(`a notice raised inside Craft Assets stays bottom-start and dismissable at ${viewport.width}x${viewport.height}`, async ({
      page,
    }) => {
      await openStudio(page, viewport);
      await page.getByTestId('ribbon-tab-file').click();
      await page.getByTestId('ribbon-manage-assets').click();
      const assetsDialog = page.getByTestId('assets-dialog');
      await expect(assetsDialog).toBeVisible();
      const dialogBefore = await assetsDialog.boundingBox();

      await page.getByTestId('assets-font-file').setInputFiles({
        name: 'Broken.ttf',
        mimeType: 'font/ttf',
        buffer: Buffer.from('not a font', 'utf8'),
      });
      await expect(page.getByTestId('toast-danger')).toBeVisible({ timeout: 15_000 });

      // Same bottom-start place as without a dialog, inside the viewport.
      const stack = (await page.getByTestId('toast-stack').boundingBox())!;
      expect(stack.x).toBeGreaterThanOrEqual(0);
      expect(stack.x).toBeLessThan(viewport.width / 4);
      expect(stack.y).toBeGreaterThan(viewport.height / 2);
      expect(stack.x + stack.width).toBeLessThanOrEqual(viewport.width);
      expect(stack.y + stack.height).toBeLessThanOrEqual(viewport.height);
      expect(await assetsDialog.boundingBox()).toEqual(dialogBefore);
      const overlaps = await page.evaluate(
        () =>
          (
            window as unknown as {
              __quireAgent: { auditLayout(): { overlayOverlaps: Array<{ target: string }> } };
            }
          ).__quireAgent.auditLayout().overlayOverlaps,
      );
      expect(overlaps.filter((o) => o.target === 'footer')).toEqual([]);

      // The notice was raised after the dialog opened; its close button still takes a pointer click.
      await page.getByTestId('toast-stack').getByRole('button', { name: 'Dismiss notification' }).click();
      await expect(page.getByTestId('toast-danger')).toBeHidden();
      await expect(assetsDialog).toBeVisible();
    });
  }
});
