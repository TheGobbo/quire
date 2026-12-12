import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { openAssetsFromPalette, openOptionsSection, waitForDraftSaved } from './helpers';

const SAMPLE_EPUB = buildSampleEpub({
  title: 'Parity Verification Book',
  chapters: 2,
  paragraphsPerChapter: 6,
});

const SAMPLE_SVG = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#8b3a2b"/></svg>',
  'utf8',
);

test.describe('Dual-Runtime Parity (Browser WASM vs Local Native)', () => {
  test('surfaces imposition scale warnings in both runtimes when trim exceeds half-sheet width', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-file').setInputFiles({
      name: 'parity-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Parity Verification Book');

    // Set trim width to 180 mm (> half of 297 mm A4 landscape = 148.5 mm) so imposer must scale down.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('select-trim-preset').click();
    await page.getByRole('option', { name: 'Custom (mm)' }).click();
    const widthInput = page.getByTestId('input-trim-width');
    await widthInput.fill('180');
    await widthInput.press('Enter');
    // Impose waits for the pending trim patch, so the committed field is all the test needs.
    await expect(widthInput).toHaveValue('180');

    // Impose and assert BOTH runtimes show the Scale badge and warning banner (never silent shrink).
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('imposed-warnings-banner')).toBeVisible();
    await expect(page.getByTestId('imposed-toolbar')).toContainText(/scale\s+\d+\.\d+%/i);
  });

  test('uploads an ornament before opening any book, persists across reload, and removes cleanly', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // The empty shell has no Ribbon; the Command Palette is the way to the asset library.
    await openAssetsFromPalette(page);
    await expect(page.getByTestId('assets-dialog')).toBeVisible();

    await page.getByTestId('assets-craft-id').fill('fleuron-parity');
    const craftFileInput = page.getByTestId('assets-ornament-file');
    await craftFileInput.setInputFiles({
      name: 'fleuron-parity.svg',
      mimeType: 'image/svg+xml',
      buffer: SAMPLE_SVG,
    });
    await expect(page.getByTestId('assets-dialog')).toContainText('fleuron-parity');

    // Reload and verify the ornament persisted in both Local Native and Browser WASM.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await openAssetsFromPalette(page);
    await expect(page.getByTestId('assets-dialog')).toContainText('fleuron-parity');

    // Remove the ornament and verify it disappears.
    await page
      .getByTestId('assets-dialog')
      .getByRole('button', { name: 'Remove ornament fleuron-parity' })
      .click();
    await expect(page.getByTestId('assets-dialog')).not.toContainText('fleuron-parity');
  });

  test('records invalid-EPUB rejection identically, preserves problem log & unsaved draft across reload', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // 1. Reject a corrupt .epub -> identical error message & trace recorded in both runtimes.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'corrupt.epub',
      mimeType: 'application/epub+zip',
      buffer: Buffer.from('not a real zip archive', 'utf8'),
    });
    await expect(page.getByTestId('toast-danger')).toContainText(/not a valid ZIP\/EPUB archive/i);

    // 2. Import a valid EPUB with a non-Latin-1 UTF-8 filename (P1 regression guard!), wait for draft save debounce, and reload WITHOUT saving to Bookshelf.
    await page.getByTestId('input-import-file').setInputFiles({
      name: '日本語の本 — العربية.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Parity Verification Book');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    await waitForDraftSaved(page, 'Parity Verification Book');

    await page.reload();
    // Unsaved work recovers cleanly across reload in BOTH runtimes (Native draft banner, Browser Storage shelf).
    if (testInfo.project.name === 'local-native') {
      await expect(page.getByTestId('draft-recovery-banner')).toBeVisible();
      await page.getByTestId('btn-restore-draft').click();
    } else {
      await expect(page.getByTestId('welcome-shelf-card')).toBeVisible();
      await page.locator('[data-testid^="welcome-shelf-open-"]').first().click();
    }
    await expect(page.getByTestId('project-title')).toHaveText('Parity Verification Book');

    // Problem log from before reload survived inside Settings → Diagnostics!
    await page.getByTestId('btn-settings').click();
    await openOptionsSection(page, 'diagnostics', 'settings-dialog');
    await expect(page.getByTestId('settings-dialog')).toContainText('corrupt.epub');
  });

  test('recovers automatically with a fresh MCP initialize after Native session expiry', async ({
    page,
    runtimeErrors,
  }, testInfo) => {
    // The expired session answers 404 (on /api/upload or /mcp) before the client initializes again.
    runtimeErrors.allow(/status of 404 \(Not Found\) \(\S+(?:\/mcp|\/api\/upload\b[^)]*)\)$/);
    test.skip(testInfo.project.name !== 'local-native', 'Native session expiry recovery check');

    const initSessionIds: string[] = [];
    page.on('response', (resp) => {
      if (resp.url().endsWith('/mcp') && resp.request().method() === 'POST') {
        const body = resp.request().postData() ?? '';
        const sid = resp.headers()['mcp-session-id'];
        if (body.includes('"method":"initialize"') && sid) {
          initSessionIds.push(sid);
        }
      }
    });

    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    expect(initSessionIds.length).toBeGreaterThanOrEqual(1);
    const firstSid = initSessionIds[initSessionIds.length - 1];

    // Expire the active session directly on the Native server.
    const delResp = await page.request.delete('/mcp', {
      headers: { 'Mcp-Session-Id': firstSid },
    });
    expect(delResp.status()).toBe(200);

    // Triggering a recoverable tool (import) must detect 404, re-run `initialize`, and succeed.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'after-expiry.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Parity Verification Book');
    expect(initSessionIds.length).toBeGreaterThanOrEqual(2);
    expect(initSessionIds[initSessionIds.length - 1]).not.toBe(firstSid);
  });
});
