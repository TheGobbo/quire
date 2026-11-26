import { expect, test } from '@playwright/test';
import { buildSampleEpub, buildSamplePng } from './fixtures';

const SAMPLE_EPUB = buildSampleEpub({ chapters: 4, paragraphsPerChapter: 4 });
const SAMPLE_PNG = buildSamplePng(48, 48);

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

    // Settings → Memory & Performance switcher works cleanly
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-memory-profile')).toBeVisible();
    await page.getByTestId('settings-memory-profile').getByText('Low Memory').click();
    await expect(page.getByTestId('settings-memory-hint')).toContainText('500 pp/vol');
    await page.getByTestId('settings-memory-profile').getByText('Balanced').click();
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
});
