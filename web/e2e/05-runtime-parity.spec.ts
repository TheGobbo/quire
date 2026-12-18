import { expect, type Page, test } from './test';
import { buildRenamedTestFontTtf, buildSampleEpub, buildSamplePng, buildZip, extractZipEntries } from './fixtures';
import {
  chooseExport,
  importEpubFromWelcome, openAssetsFromPalette, openOptionsSection, openPagePaper, openStudio, readDownloadBuffer, waitForDraftSaved,
} from './helpers';

const SAMPLE_EPUB = buildSampleEpub({
  title: 'Parity Verification Book',
  chapters: 2,
  paragraphsPerChapter: 6,
});

const SAMPLE_SVG = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#8b3a2b"/></svg>',
  'utf8',
);

async function reopenLibrary(page: Page, native: boolean) {
  if (native) {
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('assets-dialog')).toBeHidden();
  } else {
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  }
  await openAssetsFromPalette(page);
}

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
    await openPagePaper(page);
    await page.getByTestId('select-trim-preset-dialog').click();
    await page.getByRole('option', { name: 'Custom (mm)' }).click();
    const widthInput = page.getByTestId('input-trim-width-dialog');
    await widthInput.fill('180');
    await widthInput.press('Enter');
    // Impose waits for the pending trim patch, so the committed field is all the test needs.
    await expect(widthInput).toHaveValue('180');
    await page.getByTestId('page-paper-close').click();

    // Impose and assert BOTH runtimes show the Scale badge and warning banner (never silent shrink).
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('imposed-warnings-banner')).toBeVisible();
    await expect(page.getByTestId('imposed-toolbar')).toContainText(/scale\s+\d+\.\d+%/i);

    await page.setViewportSize({ width: 390, height: 844 });
    const sheet = page.getByTestId('phone-ribbon-sheet');
    await page.getByTestId('status-inspector-toggle').click();
    const inspector = page.getByTestId('craft-inspector');
    await inspector.getByRole('button', { name: 'Sheet size', exact: true }).click();
    await expect(inspector).toBeHidden();
    await expect(sheet.getByTestId('select-sheet-preset')).toBeInViewport();
    await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(sheet).toBeHidden();

    await page.getByRole('button', { name: 'Adjust page size' }).click();
    await expect(page.getByTestId('page-paper-dialog').getByTestId('select-trim-preset-dialog')).toBeInViewport();
    await expect(sheet).toBeHidden();
    await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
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

  test('stores each uploaded font under the core-given name and refuses the same uploads with the same error', async ({
    page,
  }) => {
    // Each upload carries its own 16-character family, so its row in the font list is found by it.
    const run = Date.now().toString(36).slice(-2);
    const family = (i: number) => `Name Parity ${run}${String(i).padStart(2, '0')}`;
    const similar = ['A', 'B'].map((suffix) => `${'W'.repeat(60)}${suffix}.ttf`);
    const stored: Array<{ upload: string; family: string; name: string; zip?: boolean }> = [
      ...similar.map((name) => ({ upload: name, name })),
      { upload: 'My:Font v1.ttf', name: 'MyFont_v1.ttf' },
      { upload: 'NoExtension', name: 'NoExtension.ttf' },
      { upload: `${'L'.repeat(150)}.ttf`, name: `${'L'.repeat(76)}.ttf` },
      { upload: 'Déjà Vu ｆｕｌｌ.ttf', name: 'Déjà_Vu_ｆｕｌｌ.ttf' },
      { upload: '.ttf', name: 'ttf.ttf' },
      { upload: 'CON.ttf', name: 'file_CON.ttf' },
      { upload: 'nul.ttf', name: 'file_nul.ttf', zip: true },
    ].map((c, i) => ({ ...c, family: family(i) }));
    const refused = [
      { upload: 'notfont.ttf', bytes: Buffer.from('not a font', 'utf8'), error: 'no valid TTF/OTF/TTC font faces found in file' },
      {
        upload: '-.ttf',
        bytes: buildRenamedTestFontTtf(family(stored.length)),
        error: 'invalid font filename: must include a non-empty name before the file extension',
      },
    ];

    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await openAssetsFromPalette(page);
    const assetsDialog = page.getByTestId('assets-dialog');
    await expect(assetsDialog).toBeVisible();
    const fontInput = page.getByTestId('assets-font-file');

    for (const c of stored) {
      const font = buildRenamedTestFontTtf(c.family);
      await fontInput.setInputFiles(
        c.zip
          ? { name: `${c.family}.zip`, mimeType: 'application/zip', buffer: buildZip([{ name: c.upload, data: font }]) }
          : { name: c.upload, mimeType: 'font/ttf', buffer: font },
      );
      await expect(
        assetsDialog.getByTestId(`assets-font-${c.family}`).locator('[data-q-tip]'),
      ).toHaveAttribute('data-q-tip', c.name, { timeout: 15_000 });
    }

    // The suffix may be the only way to distinguish the files being replaced.
    await page.setViewportSize({ width: 390, height: 844 });
    await fontInput.setInputFiles(similar.map((name, i) => ({
      name, mimeType: 'font/ttf', buffer: buildRenamedTestFontTtf(family(i)),
    })));
    const confirm = page.getByTestId('assets-overwrite-confirm');
    const names = confirm.locator('p').filter({ hasText: similar[0] });
    await expect(names).toContainText(similar[1]);
    expect(await names.evaluate((p) => p.scrollWidth <= p.clientWidth)).toBe(true);
    await page.keyboard.press('Escape');
    await expect(confirm).toBeHidden();

    const studio = page.locator('[data-quire-studio]');
    for (const c of refused) {
      await fontInput.setInputFiles({ name: c.upload, mimeType: 'font/ttf', buffer: c.bytes });
      await expect(studio).toHaveAttribute('data-quire-last-error', c.error, { timeout: 15_000 });
    }
    await expect(assetsDialog.getByTestId(`assets-font-${family(stored.length)}`)).toHaveCount(0);

    // Leave the Local Native library as it was.
    for (const c of stored) {
      await assetsDialog.getByRole('button', { name: `Remove font ${c.family}` }).click();
      await expect(assetsDialog.getByTestId(`assets-font-${c.family}`)).toHaveCount(0);
    }
  });

  test('shows the full disabled filename before and after choosing a recovery action', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name === 'local-native', 'The browser stores crash records in local storage');
    const entries = ['a', 'b'].map((suffix) => ({
      name: `${'W'.repeat(60)}${suffix}.ttf`, digest: suffix.repeat(64), is_system_font: false,
    }));
    await page.addInitScript((quarantined) => {
      localStorage.setItem('quire.fontQuarantine.v1', JSON.stringify({ quarantined }));
    }, entries);
    await openStudio(page, { width: 390, height: 844 });
    const banner = page.getByTestId('quarantined-font-banner');
    await expect(banner).toContainText(entries[1].name);
    expect(await banner.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await page.getByTestId('btn-quarantined-font-manage').click();
    for (const { name } of entries) {
      const row = page.getByTestId(`assets-quarantined-font-${name}`);
      const label = row.locator('[data-q-slot="filename"]');
      await expect(label).toHaveText(name);
      await expect(label).toHaveAttribute('data-q-tip', name);
      const shown = await label.locator('[data-display]').getAttribute('data-display');
      expect(shown?.split('…')).toHaveLength(2);
      expect(shown?.startsWith(name[0]) && shown.endsWith(name.slice(-5))).toBe(true);
      await label.hover();
      await expect(page.getByTestId('hover-tooltip')).toHaveText(name);
      expect(await row.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
      await page.getByTestId(`reenable-quarantined-font-${name}`).click({ trial: true });
      await page.getByTestId(`remove-quarantined-font-${name}`).click();
      const confirm = page.getByTestId('assets-quarantined-font-remove-confirm');
      await expect(confirm).toContainText(name);
      expect(await confirm.locator('p').evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
      await page.keyboard.press('Escape');
      await expect(confirm).toBeHidden();
    }
  });

  test('keeps a font stored under a raw name by an earlier version and finds it when an upload collides with it', async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name === 'local-native',
      'Only Browser Storage holds fonts stored under their raw upload name',
    );
    const legacyName = 'My:Font v1.ttf';
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await page.evaluate(
      async ({ id, bytes }) => {
        await new Promise<void>((resolve, reject) => {
          const open = indexedDB.open('quire-browser-assets', 1);
          open.onupgradeneeded = () => open.result.createObjectStore('assets', { keyPath: 'key' });
          open.onerror = () => reject(open.error);
          open.onsuccess = () => {
            const db = open.result;
            const tx = db.transaction('assets', 'readwrite');
            tx.objectStore('assets').put({
              key: `fonts:${id}`,
              category: 'fonts',
              id,
              mime: 'font/ttf',
              bytes: new Uint8Array(bytes),
            });
            tx.oncomplete = () => {
              db.close();
              resolve();
            };
            tx.onerror = () => reject(tx.error);
          };
        });
      },
      { id: legacyName, bytes: Array.from(buildRenamedTestFontTtf('Legacy Raw Names')) },
    );

    // The stored font loads under the name it was stored with.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await openAssetsFromPalette(page);
    const assetsDialog = page.getByTestId('assets-dialog');
    const tipOf = (family: string) =>
      assetsDialog.getByTestId(`assets-font-${family}`).locator('[data-q-tip]');
    await expect(tipOf('Legacy Raw Names')).toHaveAttribute('data-q-tip', legacyName, {
      timeout: 15_000,
    });

    // An upload whose stored name is the one the core gives the raw name now collides with it.
    await page.getByTestId('assets-font-file').setInputFiles({
      name: 'MyFont v1.ttf',
      mimeType: 'font/ttf',
      buffer: buildRenamedTestFontTtf('Legacy New Names'),
    });
    await expect(page.getByTestId('assets-overwrite-confirm')).toBeVisible({ timeout: 15_000 });
    await page.getByTestId('confirm-assets-overwrite').click();
    await expect(tipOf('Legacy New Names')).toHaveAttribute('data-q-tip', 'MyFont_v1.ttf', {
      timeout: 15_000,
    });
    await expect(assetsDialog.getByTestId('assets-font-Legacy Raw Names')).toHaveCount(0);

    // The replaced raw entry left Browser Storage with it.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await openAssetsFromPalette(page);
    await expect(tipOf('Legacy New Names')).toHaveAttribute('data-q-tip', 'MyFont_v1.ttf', {
      timeout: 15_000,
    });
    await expect(assetsDialog.getByTestId('assets-font-Legacy Raw Names')).toHaveCount(0);
  });

  test('protects replacement artwork from an older confirmation and a later stale deletion', async ({
    page, context,
  }, testInfo) => {
    const native = testInfo.project.name === 'local-native';
    const recovery = native ? /reopen this dialog/i : /reload this tab/i;
    const name = 'fleuron-peer';
    const upload = async (tab: Page, width: number) => {
      await tab.getByTestId('assets-craft-id').fill(name);
      await tab.getByTestId('assets-ornament-file').setInputFiles({
        name: 'decoration.png', mimeType: 'image/png', buffer: buildSamplePng(width, 32),
      });
    };
    const thumbnailWidth = (tab: Page) =>
      tab.getByTestId(`asset-thumb-ornaments-${name}`).locator('img').evaluate((img) => img.naturalWidth);
    await openStudio(page);
    await openAssetsFromPalette(page);
    await expect(page.getByTestId('assets-upload-craft')).toBeEnabled();
    await upload(page, 32);
    await expect.poll(() => thumbnailWidth(page)).toBe(32);
    await upload(page, 48);
    await expect(page.getByTestId('confirm-assets-overwrite')).toBeVisible();

    const peer = await context.newPage();
    await openStudio(peer);
    await openAssetsFromPalette(peer);
    await expect.poll(() => thumbnailWidth(peer)).toBe(32);
    await upload(peer, 64);
    await peer.getByTestId('confirm-assets-overwrite').click();
    await expect.poll(() => thumbnailWidth(peer)).toBe(64);
    await peer.close();

    await page.getByTestId('confirm-assets-overwrite').click();
    await expect(page.getByTestId('toast-danger')).toContainText(recovery);
    await expect(page.getByTestId('assets-craft-id')).toHaveValue(name);
    await page.getByTestId('toast-danger').getByRole('button', { name: 'Dismiss notification' }).click();
    await expect(page.getByTestId('toast-danger')).toHaveCount(0);
    await page.getByTestId(`remove-ornament-${name}`).click();
    await expect(page.getByTestId('toast-danger').last()).toContainText(recovery);
    if (!native) await expect.poll(() => thumbnailWidth(page)).toBe(32);
    await page.getByTestId('assets-craft-id').fill('');

    await reopenLibrary(page, native);
    await expect.poll(() => thumbnailWidth(page)).toBe(64);
    await page.getByTestId(`remove-ornament-${name}`).click();
    await expect(page.getByTestId(`remove-ornament-${name}`)).toHaveCount(0);
  });

  test('preserves a font replaced in another tab until the library is reloaded', async ({
    page, context,
  }, testInfo) => {
    const native = testInfo.project.name === 'local-native';
    const recovery = native ? /reopen this dialog/i : /reload this tab/i;
    const original = 'Legacy Test Font';
    const replacement = 'Modern Test Font';
    const upload = (tab: typeof page, family: string) =>
      tab.getByTestId('assets-font-file').setInputFiles({
        name: 'Book.ttf',
        mimeType: 'font/ttf',
        buffer: buildRenamedTestFontTtf(family),
      });
    await openStudio(page);
    await openAssetsFromPalette(page);
    await upload(page, original);
    await expect(page.getByTestId(`assets-font-${original}`)).toBeVisible();

    const peer = await context.newPage();
    await openStudio(peer);
    await openAssetsFromPalette(peer);
    await expect(peer.getByTestId(`assets-font-${original}`)).toBeVisible();
    await upload(peer, replacement);
    await peer.getByTestId('confirm-assets-overwrite').click();
    await expect(peer.getByTestId(`assets-font-${replacement}`)).toBeVisible();
    await peer.close();

    await page.getByTestId(`remove-font-${original}`).click();
    await expect(page.getByTestId('toast-danger')).toContainText(recovery);
    if (!native) await expect(page.getByTestId(`assets-font-${original}`)).toBeVisible();

    await reopenLibrary(page, native);
    await expect(page.getByTestId(`assets-font-${original}`)).toHaveCount(0);
    await page.getByTestId(`remove-font-${replacement}`).click();
    await expect(page.getByTestId(`assets-font-${replacement}`)).toHaveCount(0);
  });

  test('rejects a stale family removal without changing any member or the open book', async ({
    page, context,
  }) => {
    const family = 'Guarded Serif 01';
    const replacement = 'Guarded Serif 02';
    const files = (['Italic', 'Regular'] as const).map((face) => ({
      name: `Guarded-${face}.ttf`, data: buildRenamedTestFontTtf(family, face),
    }));
    const save = async () => {
      const download = page.waitForEvent('download');
      await (await chooseExport(page, 'quire')).click();
      return readDownloadBuffer(await download);
    };
    await openStudio(page);
    await importEpubFromWelcome(page, 'book.epub', SAMPLE_EPUB, 'Parity Verification Book');
    await openAssetsFromPalette(page);
    await page.getByTestId('assets-font-file').setInputFiles({
      name: 'family.zip', mimeType: 'application/zip', buffer: buildZip(files),
    });
    await expect(page.getByTestId(`assets-font-${family}`)).toContainText('2 files');
    await page.keyboard.press('Escape');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('select-font-family').click();
    await page.getByRole('option', { name: family, exact: true }).click();

    // Reopen the archive so its two faces are pinned, including on Local Native.
    const archive = await save();
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'book.quire', mimeType: 'application/zip', buffer: archive,
    });
    await expect(page.getByTestId('project-title')).toHaveText('Parity Verification Book');
    await openAssetsFromPalette(page);
    await page.getByTestId(`remove-font-${family}`).click();
    const confirm = page.getByTestId('confirm-remove-inuse-asset');
    await expect(confirm).toBeVisible();

    const peer = await context.newPage();
    await openStudio(peer);
    await openAssetsFromPalette(peer);
    await expect(peer.getByTestId(`assets-font-${family}`)).toContainText('2 files');
    await peer.getByTestId('assets-font-file').setInputFiles({
      name: files[1].name, mimeType: 'font/ttf', buffer: buildRenamedTestFontTtf(replacement),
    });
    await peer.getByTestId('confirm-assets-overwrite').click();
    await expect(peer.getByTestId(`assets-font-${replacement}`)).toBeVisible();
    await confirm.click();
    await expect(page.getByTestId('toast-danger').last()).toBeVisible();
    await expect(confirm).toBeHidden();
    await page.keyboard.press('Escape');
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(page.getByTestId('select-font-family')).toContainText(family);
    const members = extractZipEntries(await save()).filter((e) => e.name.startsWith('custom_fonts/'));
    for (const file of files) expect(members.some((e) => e.data.equals(file.data)), file.name).toBe(true);

    await peer.reload();
    await expect(peer.getByTestId('welcome-dropzone')).toBeVisible();
    await openAssetsFromPalette(peer);
    for (const name of [family, replacement]) {
      const row = peer.getByTestId(`assets-font-${name}`);
      await expect(row).toContainText('1 file');
      await peer.getByTestId(`remove-font-${name}`).click();
      await expect(row).toHaveCount(0);
    }
    await peer.close();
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

    // 2. Import a valid EPUB with a non-Latin-1 UTF-8 filename, wait for draft save debounce, and reload WITHOUT saving to Bookshelf.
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
    await openOptionsSection(page, 'help', 'settings-dialog');
    await expect(page.getByTestId('settings-dialog')).toContainText('corrupt.epub');
  });

  test('copies recovered drafts in visible paragraph order without discarding them', async ({
    page, runtimeErrors,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Expires the session while editing');
    runtimeErrors.allow(/status of 404 \(Not Found\) \(\S+\/mcp\)$/);
    const copied: string[] = [];
    await page.exposeFunction('recordCopy', (text: string) => { copied.push(text); });
    await page.addInitScript(() => {
      const writeText = (window as Window & { recordCopy: (text: string) => Promise<void> }).recordCopy;
      Object.defineProperty(navigator, 'clipboard', { value: { writeText } });
    });
    const session = page.waitForResponse((res) => res.url().endsWith('/mcp') &&
      res.request().method() === 'POST' && res.request().postDataJSON().method === 'initialize');
    await openStudio(page, { width: 390, height: 740 });
    const sid = (await session).headers()['mcp-session-id']!;
    const id = (name: string) => page.getByTestId(name);
    await id('input-import-file').setInputFiles({
      name: 'drafts.md', mimeType: 'text/markdown', buffer: Buffer.from('# Drafts\n\nOne.\n\nTwo.'),
    });
    await id('view-mode-edit').click();
    const values = ['  <em>水\nمسودة  ', '  Second  '];
    for (const index of [1, 0]) {
      await id(`block-prose-1-${index}`).click();
      await id(`block-editor-1-${index}`).fill(values[index]!);
    }
    expect((await page.request.delete('/mcp', { headers: { 'Mcp-Session-Id': sid } })).ok()).toBe(true);
    await id('block-editor-1-0').press('Control+Enter');
    await id('recover-text').click();
    const dialog = id('recover-text-dialog');
    const fields = dialog.locator('textarea');
    await expect(fields).toHaveCount(2);
    const labels = await fields.evaluateAll((els) => els.map((el) => el.getAttribute('aria-label')));
    expect(labels.every(Boolean)).toBe(true);
    const all = id('copy-all-drafts');
    await expect(all).toBeEnabled();
    await all.press('Enter');
    await expect.poll(() => copied).toEqual([values.map((text, i) => `${labels[i]}\n${text}`).join('\n\n')]);
    await expect(all).toBeFocused();
    const results = dialog.getByRole('status').filter({ hasText: 'Copied' });
    await expect(results).toHaveCount(1);
    await dialog.getByTestId(/^copy-draft-/).last().click();
    await expect.poll(() => copied.at(-1)).toBe(values[1]);
    await expect(results).toHaveCount(1);
    await dialog.getByTestId(/^cancel-block-/).last().click();
    await id('discard-text').click();
    await expect(all).toBeHidden();
    await expect(results).toHaveCount(0);
    await expect(fields).toHaveCount(1);
    await expect(fields.first()).toHaveValue(values[0]!);
    await dialog.getByTestId(/^copy-draft-/).click();
    await expect.poll(() => copied.at(-1)).toBe(values[0]);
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
