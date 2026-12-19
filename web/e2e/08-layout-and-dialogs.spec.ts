import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf, buildSamplePng, loadGrandChronicleEpub } from './fixtures';
import {
  dismissVisibleNotices,
  expectShellPinned,
  importEpubFromWelcome,
  openOptionsSection,
  openPagePaper,
  openStudio,
  readDownloadBuffer,
  settleEdit,
} from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();

const offCentreControls = (page: Page) =>
  page.evaluate(
    () =>
      (window as unknown as { __quireAgent: { auditLayout: () => { offCentreControls: unknown[] } } }).__quireAgent.auditLayout()
        .offCentreControls,
  );
const SAMPLE_EPUB = buildSampleEpub({ title: 'Dialog Exit Rules', chapters: 4, paragraphsPerChapter: 6 });
const SMALL_PDF = buildSamplePdf({
  pages: 16,
  widthMm: 148,
  heightMm: 210,
  title: 'Replacement Monograph',
});

test.describe('Layout Invariants, Dialog Geometry & Unsaved-Work Guards', () => {
  test('hover path stays continuous on short and long blocks, and multi-panel jumps keep ribbon & status bar pinned', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Select Chapter 1 (which opens with a short 1-line dialogue block + longer prose blocks + plate).
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const ch1Node = page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 1:/ }).first();
    await ch1Node.click();
    await expect(page.getByTestId('text-edit-view')).toContainText(/Chapter 1:/);

    // 1. Hover path invariant across BOTH a normal block and a short 1-line block:
    // moving laterally toward Delete NEVER drops :hover, and .msTools stays vertically inside .msBlock.
    const blocks = page.locator('[data-testid^="block-card-"]');
    const sampleIndices = [0, 1, 2];
    for (const idx of sampleIndices) {
      const block = blocks.nth(idx);
      const delBtn = block.locator('[data-testid^="delete-block-"]');
      const blockBox = await block.boundingBox();
      const delBox = await delBtn.boundingBox();
      expect(blockBox && delBox).toBeTruthy();

      // Tool buttons must sit strictly inside the block bounds vertically & horizontally
      expect(delBox!.y).toBeGreaterThanOrEqual(blockBox!.y - 1);
      expect(delBox!.y + delBox!.height).toBeLessThanOrEqual(blockBox!.y + blockBox!.height + 1);
      expect(delBox!.x + delBox!.width).toBeLessThanOrEqual(blockBox!.x + blockBox!.width + 1);

      const startX = blockBox!.x + blockBox!.width * 0.4;
      const endX = delBox!.x + delBox!.width / 2;
      const midY = delBox!.y + delBox!.height / 2;
      for (let step = 0; step <= 8; step++) {
        await page.mouse.move(startX + ((endX - startX) * step) / 8, midY);
        const pointerEvents = await delBtn.evaluate(
          (el) => window.getComputedStyle(el.parentElement!).pointerEvents,
        );
        expect(pointerEvents).toBe('auto');
      }
    }

    // 2. Multi-panel stress test on novel-scale book: LeftPane + Craft Inspector + Smart Typography
    // jumping across distant chapters must NEVER push the ribbon off-screen or create a void below Inspector.
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smartPanel = page.getByTestId('smart-typography-dialog');
    await expect(smartPanel).toBeVisible();

    const diffCards = smartPanel.locator('[data-testid^="diff-card-"]');
    await expect(diffCards.first()).toBeVisible({ timeout: 20_000 });
    const cardCount = await diffCards.count();
    const jumpCard = diffCards.nth(Math.min(cardCount - 1, 8));
    const [, jumpNode, jumpBlock] = /^diff-card-(\d+)-(\w+)$/.exec(
      (await jumpCard.getAttribute('data-testid'))!,
    )!;
    await jumpCard.click();
    // The jump is over once Text view shows the target paragraph.
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'edit');
    if (jumpBlock !== 'title') {
      await expect(page.getByTestId(`block-card-${jumpNode}-${jumpBlock}`)).toBeInViewport();
    }
    await expectShellPinned(page);

    // 3. Leaving Edit auto-closes Smart Typography right panel cleanly
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(smartPanel).toHaveCount(0);
    await page.getByTestId('status-inspector-toggle').click();

    // 4. Pressing Escape with Settings open over Find & Replace closes only Settings; next Escape returns to Quick Find, then closes it.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.getByTestId('btn-quick-find-review').click();
    const findPanel = page.getByTestId('find-replace-dialog');
    await expect(findPanel).toBeVisible();
    await page.getByTestId('btn-settings').click();
    const settingsDialog = page.getByTestId('settings-dialog');
    await expect(settingsDialog).toBeVisible();
    await openOptionsSection(page, 'help', 'settings-dialog');
    // Dismissing a toast while a clean modal is open must not close the modal via outside-press.
    await page.getByTestId('settings-copy-report').click();
    const toastStack = page.getByTestId('toast-stack');
    await expect(toastStack).toBeVisible();
    await toastStack.getByRole('button', { name: 'Dismiss notification' }).first().click();
    await expect(toastStack).toBeHidden();
    await expect(settingsDialog).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(settingsDialog).toBeHidden();
    await expect(findPanel).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(findPanel).toHaveCount(0);
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('quick-find-bar')).toHaveCount(0);

    await expect(studio).toHaveAttribute('data-quire-runtime', /browser_wasm|local_native/);
  });

  test('workspace dialogs lock geometry, align slider thumbs, promote to full-screen on compact viewports, and decouple Typeset from Impose', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Illustrations Studio: locked size across placements, centered slider thumb, zoom pill visible
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    await expect(page.getByTestId('image-preview-zoom-pill')).toBeVisible();

    const inlineBox = await imgDialog.boundingBox();
    const sliderAlign = await page.evaluate(() => {
      const thumb = document.querySelector<HTMLElement>('[data-testid="image-width-thumb"]');
      const track = document.querySelector<HTMLElement>('[data-testid="image-width-track"]');
      if (!thumb || !track) return 999;
      const t = thumb.getBoundingClientRect();
      const tr = track.getBoundingClientRect();
      return Math.abs(t.top + t.height / 2 - (tr.top + tr.height / 2));
    });
    expect(sliderAlign).toBeLessThanOrEqual(2);

    await imgDialog.getByRole('radio', { name: 'Plate' }).click();
    const plateBox = await imgDialog.boundingBox();
    await imgDialog.getByRole('radio', { name: 'Hidden' }).click();
    const hiddenBox = await imgDialog.boundingBox();
    expect(Math.abs(inlineBox!.height - plateBox!.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(inlineBox!.height - hiddenBox!.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(inlineBox!.width - plateBox!.width)).toBeLessThanOrEqual(1);

    // Compact viewport (< 820px): horizontal filmstrip MUST NOT crush preview/controls to zero height
    await page.setViewportSize({ width: 760, height: 700 });
    const zoomPillBox = await page.getByTestId('image-preview-zoom-pill').boundingBox();
    expect(zoomPillBox && zoomPillBox.height > 16).toBe(true);
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await page.setViewportSize({ width: 1280, height: 800 });

    // 2. Book Options: Reset Defaults, Fonts & Ornaments shortcut, and compact viewport full-screen sheet
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptDialog = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptDialog).toBeVisible();
    await expect(page.getByTestId('book-options-reset')).toBeVisible();
    await expect(page.getByTestId('book-options-reset')).toBeDisabled();
    await bookOptDialog.getByRole('button', { name: 'Close' }).click();
    await expect(bookOptDialog).toBeHidden();
    for (const handOff of HAND_OFFS) await expectReturnWhereLeft(page, handOff);

    // Compact monitor (1000x650) -> full-screen responsive sheet
    await page.setViewportSize({ width: 1000, height: 650 });
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(bookOptDialog).toBeVisible();
    const compactBox = await bookOptDialog.boundingBox();
    expect(compactBox!.x).toBe(0);
    expect(compactBox!.y).toBe(0);
    expect(compactBox!.width).toBe(1000);
    expect(compactBox!.height).toBe(650);
    await bookOptDialog.getByRole('button', { name: 'Close' }).click();
    await page.setViewportSize({ width: 1280, height: 800 });

    // 3. Returning from Impose to Typeset leaves the Sheets view & edits stay in fast preview (no surprise full recompile)
    // Split first so Vol 1 is quick (~100 pp) for fast compile/impose toggle verification
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    await expect(page.getByTestId('split-books-dialog')).toBeVisible();
    await page.getByTestId('split-target-pages').fill('80');
    await page.getByTestId('split-target-pages').blur();
    await page.getByTestId('split-suggest').click();
    await page.getByTestId('confirm-split-books').click();
    // The dialog closes once the split succeeds; the split ends by resetting compiled output,
    // so wait for it to finish before compiling.
    await expect(page.getByTestId('split-books-dialog')).toBeHidden({ timeout: 30_000 });
    await expect(studio).toHaveAttribute('data-quire-last-toast', /Updated \d+ book/, {
      timeout: 30_000,
    });
    await expect(studio).toHaveAttribute('data-quire-busy', '');

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 60_000 });
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });

    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);

    await settleEdit(page, 'The Grand Bindery Chronicle', () =>
      page.getByTestId('switch-justify').click(),
    );
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'idle');
    await expect(studio).toHaveAttribute('data-quire-canvas-view', 'spread');
    await expect(page.getByTestId('imposed-sheet-stage')).toHaveCount(0);
  });

  test('Studio Settings keeps one size on every section at desktop, laptop and phone widths, and centres its buttons on a phone', async ({
    page,
  }) => {
    for (const { viewport, locale } of [
      { viewport: { width: 1366, height: 768 }, locale: 'en' },
      { viewport: { width: 1024, height: 768 }, locale: 'en' },
      { viewport: { width: 390, height: 844 }, locale: 'en' },
      // The longest labels: one that wraps on a phone takes the button's free width, and its icon
      // can no longer centre with it.
      { viewport: { width: 390, height: 844 }, locale: 'de' },
    ]) {
      const at = `${viewport.width}x${viewport.height} ${locale}`;
      // Init scripts run in the order they were added, so the last locale set wins.
      await page.addInitScript((l) => window.localStorage.setItem('quire.locale', l), locale);
      await openStudio(page, viewport);
      await page.getByTestId('btn-settings').click();
      const dialog = page.getByTestId('settings-dialog');
      await expect(dialog).toBeVisible();
      const tabs = dialog.locator('[data-section-tab]');
      expect(await tabs.count(), at).toBeGreaterThan(1);
      const first = await dialog.boundingBox();
      if (!first) throw new Error(`no Settings box at ${at}`);
      // 800 x 560 where the window has room for it; inside the window everywhere.
      if (viewport.width === 1366) {
        expect(first.width, at).toBeCloseTo(800, 0);
        expect(first.height, at).toBeCloseTo(560, 0);
      }
      expect(first.x, at).toBeGreaterThanOrEqual(0);
      expect(first.y, at).toBeGreaterThanOrEqual(0);
      expect(first.x + first.width, at).toBeLessThanOrEqual(viewport.width);
      expect(first.y + first.height, at).toBeLessThanOrEqual(viewport.height);
      for (let i = 0; i < (await tabs.count()); i++) {
        const tab = tabs.nth(i);
        await tab.click();
        await expect(tab).toHaveAttribute('aria-selected', 'true');
        const box = await dialog.boundingBox();
        const where = `${at} ${await tab.getAttribute('data-section-tab')}`;
        expect(box?.width, where).toBe(first.width);
        expect(box?.height, where).toBe(first.height);
        expect(box?.y, where).toBe(first.y);
        if (viewport.width < 600) {
          expect(await offCentreControls(page), `${where}: off-centre controls`).toEqual([]);
        }
      }
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
    }
  });

  // German has the longest rule names; English wraps one of them too.
  for (const locale of ['en', 'de'] as const) {
    test(`Smart Typography shows every rule name whole beside its example and count at desktop and laptop widths (${locale})`, async ({
      page,
    }) => {
      await page.addInitScript((l) => window.localStorage.setItem('quire.locale', l), locale);
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'dialog-exit-rules.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
      await page.getByTestId('ribbon-tab-edit').click();
      await page.getByTestId('ribbon-smart-typography').click();
      const rules = page.getByTestId('edit-rules-pane');
      await expect(rules).toBeVisible();
      for (const width of [1366, 1024]) {
        await page.setViewportSize({ width, height: 768 });
        const at = `${width} ${locale}`;
        await dismissVisibleNotices(page);
        // The panel settles into the new width over a few frames, so the audit is read until it does.
        await expect.poll(async () => (await auditLayout(page)).clippedControls, { message: `${at}: clipped` }).toEqual([]);
        // A name on two lines grows its row, so it stays inside the row and the count stays centred.
        const rows = await rules.locator('[data-testid^="smart-rule-filter-"]').evaluateAll((names) =>
          names.map((name) => {
            // The name sits in the row's first cell; the count is the row's last cell.
            const row = name.parentElement!.parentElement!;
            const n = name.getBoundingClientRect();
            const r = row.getBoundingClientRect();
            const c = row.lastElementChild!.getBoundingClientRect();
            return {
              rule: name.dataset.testid,
              overflow: Math.max(r.top - n.top, n.bottom - r.bottom),
              countOffset: Math.abs(c.top + c.height / 2 - (r.top + r.height / 2)),
            };
          }),
        );
        expect(rows.length, at).toBeGreaterThan(1);
        for (const row of rows) {
          expect(row.overflow, `${at} ${row.rule}: name inside its row`).toBeLessThanOrEqual(0.5);
          expect(row.countOffset, `${at} ${row.rule}: count centred on its row`).toBeLessThanOrEqual(1);
        }
      }
    });
  }

  test('a long book title and a long ornament name are cut only where the user named them, and a long select value wraps inside its row', async ({
    page,
  }, testInfo) => {
    const title = 'The Exceedingly Long and Winding Chronicle of the Bindery at the Edge of the Northern Sea';
    // Asset IDs stop at 80 characters; this one is still wider than a phone row.
    const ornament = 'victorian-flourish-divider-large-v2-final-approved-for-the-second-printing';
    const audit = async (where: string) => {
      const report = await auditLayout(page);
      expect(report.clippedControls, `${where}: clipped`).toEqual([]);
    };

    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'long-title.epub', buildSampleEpub({ title }), title);

    // Keep the book on the shelf: the browser shelf autosaves it, and Local Native, which deletes an
    // unsaved draft on Close Book, needs it saved to the library.
    await page.getByTestId('ribbon-tab-file').click();
    if (testInfo.project.name === 'local-native') {
      await page.getByTestId('ribbon-open-bookshelf').click();
      await page.getByTestId('bookshelf-save-btn').click();
      await expect(page.locator('[data-testid^="bookshelf-entry-"]').filter({ hasText: title })).toHaveCount(1);
      await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
    }
    // The book title on its shelf card is the user's text: it may end in an ellipsis.
    await page.getByTestId('ribbon-close-book').click();
    const card = page.locator('[data-testid^="welcome-shelf-open-"]', { hasText: title });
    await expect(card).toBeVisible({ timeout: 15_000 });
    for (const viewport of [
      { width: 1366, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(viewport);
      await audit(`shelf ${viewport.width}`);
    }
    await page.setViewportSize({ width: 1366, height: 768 });
    await card.click();
    await expect(page.getByTestId('project-title')).toHaveText(title);

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    const assets = page.getByTestId('assets-dialog');
    await expect(assets).toBeVisible();
    await page.getByTestId('assets-ornament-file').setInputFiles({
      name: `${ornament}.png`,
      mimeType: 'image/png',
      buffer: buildSamplePng(64, 64),
    });
    await expect(page.getByTestId(`asset-thumb-ornaments-${ornament}`)).toBeVisible({ timeout: 15_000 });
    await audit('assets');
    await assets.getByRole('button', { name: 'Close' }).click();
    await expect(assets).toBeHidden();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'opener');
    const select = page.getByTestId('select-heading-ornament');
    await select.click();
    await page.getByRole('option', { name: ornament }).click();
    await expect(select).toContainText(ornament);
    for (const viewport of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(viewport);
      const at = `book options ${viewport.width}`;
      // Only the dialog's own controls: the subject here is the select row. The top bar is left out
      // on purpose: at 1024 on Local Native a long book title still pushes Quit past the window,
      // an open top-bar finding.
      const clippedInDialog = async () => {
        const ids = ((await auditLayout(page)).clippedControls as { testId: string | null }[]).map((c) => c.testId);
        return page
          .getByTestId('typeset-craft-dialog')
          .evaluate((dialog, list) => list.filter((id) => id === null || dialog.querySelector(`[data-testid="${id}"]`)), ids);
      };
      await expect.poll(clippedInDialog, { message: `${at}: clipped` }).toEqual([]);
      // The value is a name the user chose: it wraps inside the trigger, which stays inside its row.
      const fit = await select.evaluate((trigger) => {
        const row = trigger.closest('[data-q-slot="select"]')!.parentElement!.getBoundingClientRect();
        const box = trigger.getBoundingClientRect();
        const value = trigger.querySelector<HTMLElement>('[data-slot="select-value"]')!;
        return {
          past: Math.max(row.left - box.left, box.right - row.right),
          cut: value.scrollWidth - value.clientWidth,
        };
      });
      expect(fit.past, `${at}: select inside its row`).toBeLessThanOrEqual(0.5);
      expect(fit.cut, `${at}: whole value`).toBeLessThanOrEqual(1);
    }
  });

  test('Local Native Settings wraps a long theme.css path inside the Advanced section', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Custom theme.css exists only in Local Native');
    const longPath =
      'C:\\Users\\Maria-Fernanda.Albuquerque-Goncalves\\AppData\\Roaming\\quire\\profiles\\bindery-workshop\\theme.css';
    await page.route('**/api/info', async (route) => {
      const response = await route.fetch();
      const info = (await response.json()) as Record<string, unknown>;
      await route.fulfill({ response, json: { ...info, custom_theme_css_path: longPath } });
    });
    for (const viewport of [
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      const at = `${viewport.width}x${viewport.height}`;
      await openStudio(page, viewport);
      await page.getByTestId('btn-settings').click();
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      const pathNote = page.getByTestId('settings-theme-path');
      await expect(pathNote).toContainText('bindery-workshop');
      const scroller = page.locator('[data-testid="settings-dialog"] [data-q-slot="options-scroll"]');
      const [note, pane] = await Promise.all([pathNote.boundingBox(), scroller.boundingBox()]);
      expect(note && pane && note.x + note.width <= pane.x + pane.width + 0.5, at).toBe(true);
      expect(
        await scroller.evaluate((el) => el.scrollWidth - el.clientWidth),
        at,
      ).toBeLessThanOrEqual(0);
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('settings-dialog')).toBeHidden();
    }
  });

  test('a draft guards replacement through Cancel and portable download until explicit discard', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // Make an uncommitted text draft -> persists across view switches & arms beforeunload!
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const firstEditor = page.locator('[data-testid^="block-editor-"]').first();
    const origDraftVal = await firstEditor.inputValue();
    await firstEditor.fill(`${origDraftVal} [unsaved draft note]`);
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('svg-preview-stage')).toBeVisible({ timeout: 20_000 });
    await page.getByTestId('view-mode-edit').click();
    await expect(page.locator('[data-testid^="block-editor-"]').first()).toHaveValue(
      `${origDraftVal} [unsaved draft note]`,
    );

    const armed = await page.evaluate(() => {
      const ev = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(ev);
      return ev.defaultPrevented;
    });
    expect(armed).toBe(true);

    // Attempt to import another book over the active project via File ribbon
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'replacement.pdf',
      mimeType: 'application/pdf',
      buffer: SMALL_PDF,
    });
    const confirmDialog = page.getByTestId('replace-book-confirm');
    await expect(confirmDialog).toBeVisible();

    const dispatchWindowDrop = async (fileName: string) => {
      const pdfB64 = SMALL_PDF.toString('base64');
      await page.evaluate(
        ({ b64, name }) => {
          const raw = atob(b64);
          const bytes = new Uint8Array(raw.length);
          for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
          const dt = new DataTransfer();
          dt.items.add(new File([bytes], name, { type: 'application/pdf' }));
          window.dispatchEvent(new DragEvent('dragover', { dataTransfer: dt, cancelable: true }));
          window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, cancelable: true }));
        },
        { b64: pdfB64, name: fileName },
      );
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
    };

    // Window file drop over Replace confirmation must not morph, stack, or replace the book.
    await dispatchWindowDrop('dropped-over-replace.pdf');
    await expect(confirmDialog).toHaveCount(1);
    await expect(confirmDialog).toBeVisible();
    await expect(confirmDialog).toContainText('replacement.pdf');
    await expect(confirmDialog).not.toContainText('dropped-over-replace.pdf');
    await expect(page.getByTestId('project-title')).toHaveText('The Grand Bindery Chronicle');

    await confirmDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirmDialog).toBeHidden();
    await expect(page.getByTestId('project-title')).toHaveText('The Grand Bindery Chronicle');

    // Window file drop over Close confirmation must not morph it into Replace or replace the book.
    await page.getByTestId('ribbon-close-book').click();
    await expect(confirmDialog).toBeVisible();
    await expect(page.getByTestId('confirm-close-book')).toBeVisible();
    await dispatchWindowDrop('dropped-over-close.pdf');
    await expect(confirmDialog).toHaveCount(1);
    await expect(page.getByTestId('confirm-close-book')).toBeVisible();
    await expect(page.getByTestId('confirm-replace-book')).toHaveCount(0);
    await expect(confirmDialog).not.toContainText('dropped-over-close.pdf');
    await expect(page.getByTestId('project-title')).toHaveText('The Grand Bindery Chronicle');
    await confirmDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirmDialog).toBeHidden();

    // A download never resolves a draft or accepts the pending replacement.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'replacement.pdf',
      mimeType: 'application/pdf',
      buffer: SMALL_PDF,
    });
    await expect(confirmDialog).toBeVisible();
    const [quireDl] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('replace-book-download').click(),
    ]);
    expect(quireDl.suggestedFilename()).toMatch(/\.quire$/);
    const quireBuf = await readDownloadBuffer(quireDl);
    expect(quireBuf.subarray(0, 2).toString('ascii')).toBe('PK');

    await expect(confirmDialog).toBeVisible();
    await expect(page.getByTestId('replace-book-review')).toBeEnabled();
    expect(await page.evaluate(() => window.__quireAgent.getCraftTelemetry().textDraftCount)).toBe(1);
    await page.getByTestId('confirm-replace-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('Replacement Monograph', {
      timeout: 30_000,
    });
  });
});

/** A dialog that hands off to another one, which returns to it when it closes. */
interface HandOff {
  openParent: (page: Page) => Promise<void>;
  parent: string;
  section: string;
  opener: string;
  child: string;
  childCloseName: string;
  /** A window short enough that this section's sheet scrolls; 400 when unset. */
  height?: number;
}

const openBookOptions = async (page: Page) => {
  await page.getByTestId('ribbon-tab-typeset').click();
  await page.getByTestId('btn-more-typeset-options').click();
};

const HAND_OFFS: readonly HandOff[] = [
  {
    openParent: openBookOptions,
    parent: 'typeset-craft-dialog',
    section: 'openings',
    opener: 'book-options-open-assets',
    child: 'assets-dialog',
    childCloseName: 'Close',
  },
  {
    openParent: openBookOptions,
    parent: 'typeset-craft-dialog',
    section: 'pages',
    opener: 'book-options-customize-pages',
    child: 'page-design-dialog',
    childCloseName: 'Close',
  },
  {
    openParent: async (page) => {
      await page.getByTestId('ribbon-tab-impose').click();
      await page.getByTestId('ribbon-impose-options').click();
    },
    parent: 'impose-options-dialog',
    section: 'signatures',
    opener: 'impose-options-open-signatures-map',
    child: 'signatures-dialog',
    childCloseName: 'Close',
    // The Signatures sheet fits a 400 px window whole.
    height: 320,
  },
];

/**
 * A dialog that hands off to another comes back where the user left it: the same section and
 * scroll, with focus on the control that opened the other dialog. Meanwhile it is gone from the
 * page, so only the open dialog takes keys, dismissals and audits.
 */
async function expectReturnWhereLeft(page: Page, handOff: HandOff) {
  // A short window, so the sheet scrolls.
  await page.setViewportSize({ width: 1280, height: handOff.height ?? 400 });
  await handOff.openParent(page);
  const parent = page.getByTestId(handOff.parent);
  await expect(parent).toBeVisible();
  await openOptionsSection(page, handOff.section, handOff.parent);
  const opener = page.getByTestId(handOff.opener);
  const sideScroll = parent.locator('[data-q-slot="options-scroll"]');
  // Scroll the sheet down as far as it goes while the opener stays in view.
  const leftAt = await sideScroll.evaluate((el, testId) => {
    el.scrollTop = el.scrollHeight;
    el.querySelector(`[data-testid="${testId}"]`)!.scrollIntoView({ block: 'nearest' });
    return el.scrollTop;
  }, handOff.opener);
  expect(leftAt, handOff.opener).toBeGreaterThan(0);
  await opener.click();

  const child = page.getByTestId(handOff.child);
  await expect(parent).toBeHidden();
  await expect(child).toBeVisible();
  await expect(page.locator('[role="dialog"], [role="alertdialog"]')).toHaveCount(1);
  const listed = await page.evaluate(() =>
    (
      window as unknown as {
        __quireAgent: { auditLayout: () => { openDialogs: { testId: string | null }[] } };
      }
    ).__quireAgent
      .auditLayout()
      .openDialogs.map((d) => d.testId),
  );
  expect(listed).not.toContain(handOff.parent);

  await child.getByRole('button', { name: handOff.childCloseName, exact: true }).click();
  await expect(child).toBeHidden();
  await expect(parent).toBeVisible();
  await expect(parent.getByTestId(`options-section-${handOff.section}`)).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect(opener).toBeFocused();
  expect(await sideScroll.evaluate((el) => el.scrollTop), handOff.opener).toBe(leftAt);

  await parent.getByRole('button', { name: 'Close' }).click();
  await expect(parent).toBeHidden();
  await page.setViewportSize({ width: 1280, height: 800 });
}

interface DialogAudit {
  contrastIssues: unknown[];
  clippedControls: unknown[];
  occludedControls: unknown[];
}

const auditLayout = (page: Page) =>
  page.evaluate(
    () =>
      (window as unknown as { __quireAgent: { auditLayout: () => DialogAudit } }).__quireAgent.auditLayout(),
  );

/** Presses the backdrop beside an open dialog, clear of its box. */
async function clickBackdrop(page: Page, dialog: Locator) {
  const box = (await dialog.boundingBox())!;
  const viewport = page.viewportSize()!;
  const x = box.x > 8 ? box.x / 2 : viewport.width - 4;
  const y = box.x > 8 ? box.y + box.height / 2 : 4;
  await page.mouse.click(x, y);
}

/** Every exit from a dirty dialog asks first; Keep editing returns to the same draft. */
async function expectGuardKeeps(page: Page, dialog: Locator, field: Locator, draft: string) {
  const guard = dialog.getByTestId('dialog-dirty-guard');
  await expect(guard).toBeVisible();
  await expect(dialog.getByTestId('dialog-dirty-keep')).toBeFocused();
  await dialog.getByTestId('dialog-dirty-keep').click();
  await expect(guard).toBeHidden();
  await expect(dialog).toBeVisible();
  await expect(field).toHaveValue(draft);
}

async function discardFromGuard(dialog: Locator) {
  await expect(dialog.getByTestId('dialog-dirty-guard')).toBeVisible();
  await dialog.getByTestId('dialog-dirty-discard').click();
  await expect(dialog).toBeHidden();
}

const dismissButton = (dialog: Locator) => dialog.getByRole('button', { name: 'Dismiss dialog' });

// An option row whose control is one action button stands as tall as the selects beside it, and
// its label fits, on every screen and in the longest locales.
for (const locale of ['de', 'fr'] as const) {
  test.describe(`option-row action buttons in ${locale}`, () => {
    test.use({ locale });

    test('match the selects beside them at Web wide, Web tight and Phone', async ({ page }) => {
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'buttons.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
      const rows = [
        {
          open: openBookOptions,
          dialog: 'typeset-craft-dialog',
          section: 'openings',
          button: 'book-options-open-assets',
        },
        {
          open: openBookOptions,
          dialog: 'typeset-craft-dialog',
          section: 'pages',
          button: 'book-options-customize-pages',
        },
        {
          open: async (p: Page) => {
            await p.getByTestId('ribbon-tab-impose').click();
            await p.getByTestId('ribbon-impose-options').click();
          },
          dialog: 'impose-options-dialog',
          section: 'signatures',
          button: 'impose-options-open-signatures-map',
        },
      ];
      for (const row of rows) {
        await page.setViewportSize({ width: 1366, height: 768 });
        await row.open(page);
        const dialog = page.getByTestId(row.dialog);
        await expect(dialog).toBeVisible();
        for (const screen of [
          { name: 'Web wide', width: 1366, height: 768 },
          { name: 'Web tight', width: 1024, height: 768 },
          { name: 'Phone', width: 390, height: 844 },
        ]) {
          await page.setViewportSize({ width: screen.width, height: screen.height });
          await openOptionsSection(page, row.section, row.dialog);
          const button = page.getByTestId(row.button);
          await button.scrollIntoViewIfNeeded();
          const at = `${row.button}, ${screen.name}`;
          const measured = await button.evaluate((el, dialogId) => {
            const sheet = el.closest('[data-q-slot="options-sheet"]');
            const selects = [
              ...(sheet ?? document).querySelectorAll<HTMLElement>('[data-q-slot="select"]'),
              ...document.querySelectorAll<HTMLElement>(
                `[data-testid="${dialogId}"] [data-q-slot="select"]`,
              ),
            ].filter((s) => s.getBoundingClientRect().height > 0);
            return {
              button: el.getBoundingClientRect().height,
              select: selects[0]?.getBoundingClientRect().height ?? null,
              clipped: el.scrollWidth > el.clientWidth + 1,
              fits:
                el.getBoundingClientRect().right <=
                (el.parentElement?.getBoundingClientRect().right ?? Infinity) + 0.5,
            };
          }, row.dialog);
          expect(measured.select, at).not.toBeNull();
          expect(measured.button, at).toBeCloseTo(measured.select!, 0);
          expect(measured.clipped, `${at}: the label fits its button`).toBe(false);
          expect(measured.fits, `${at}: the button fits its row`).toBe(true);
        }
        await page.setViewportSize({ width: 1366, height: 768 });
        await page.keyboard.press('Escape');
        await expect(dialog).toBeHidden();
      }
    });

    test('the footer names each section in its reset, whole, and Close never moves', async ({ page }) => {
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'buttons.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
      const dialogs = [
        {
          open: openBookOptions,
          dialog: 'typeset-craft-dialog',
          reset: 'book-options-reset',
          close: 'book-options-close',
          sections: ['opener', 'accent', 'heads', 'openings', 'pre', 'pages'],
        },
        {
          open: async (p: Page) => {
            await p.getByTestId('ribbon-tab-impose').click();
            await p.getByTestId('ribbon-impose-options').click();
          },
          dialog: 'impose-options-dialog',
          reset: 'impose-options-reset',
          close: 'impose-options-close',
          sections: ['signatures', 'duplex', 'creep', 'marks'],
        },
        {
          open: async (p: Page) => void (await openPagePaper(p)),
          dialog: 'page-paper-dialog',
          reset: 'page-paper-reset',
          close: 'page-paper-close',
          sections: ['paper', 'margins'],
        },
      ];
      // The full label at Web wide; a phone shows the short one and keeps this as the name.
      const fullLabels = new Map<string, string>();
      for (const screen of [
        { name: 'Web wide', width: 1366, height: 768 },
        { name: 'Phone', width: 390, height: 844 },
      ]) {
        await page.setViewportSize({ width: screen.width, height: screen.height });
        for (const row of dialogs) {
          await row.open(page);
          const dialog = page.getByTestId(row.dialog);
          await expect(dialog).toBeVisible();
          let closeAt: { x: number; y: number } | null = null;
          for (const section of row.sections.length ? row.sections : [null]) {
            if (section) await openOptionsSection(page, section, row.dialog);
            const at = `${row.dialog} ${section ?? ''}, ${screen.name}`;
            const reset = page.getByTestId(row.reset);
            const close = page.getByTestId(row.close);
            await expect(reset, at).toBeVisible();
            const key = `${row.dialog} ${section ?? ''}`;
            if (screen.name === 'Web wide') fullLabels.set(key, (await reset.textContent())!.trim());
            else await expect(reset, at).toHaveAccessibleName(fullLabels.get(key)!);
            const measured = await reset.evaluate((el, closeId) => {
              const box = el.getBoundingClientRect();
              const closeBox = document.querySelector(`[data-testid="${closeId}"]`)!.getBoundingClientRect();
              const footerBox = el.closest('[role="dialog"]')!.getBoundingClientRect();
              return {
                clipped: [el, ...el.querySelectorAll<HTMLElement>('*')].some((n) => n.scrollWidth > n.clientWidth + 1),
                inside: box.left >= footerBox.left - 0.5 && box.right <= footerBox.right + 0.5,
                apart: box.right <= closeBox.left + 0.5 || box.bottom <= closeBox.top + 0.5,
              };
            }, row.close);
            expect(measured.clipped, `${at}: the reset label shows whole`).toBe(false);
            expect(measured.inside, `${at}: the reset fits the dialog`).toBe(true);
            expect(measured.apart, `${at}: the reset stays clear of Close`).toBe(true);
            const box = (await close.boundingBox())!;
            closeAt ??= { x: box.x, y: box.y };
            expect({ x: box.x, y: box.y }, `${at}: Close keeps its place`).toEqual(closeAt);
          }
          await page.keyboard.press('Escape');
          await expect(dialog).toBeHidden();
        }
      }
    });
  });
}

test.describe('Dialog exit rules: numeric commit parity, unsaved-change guard, Custom Pages return', () => {
  test('live-applying dialogs keep a typed number on focused Escape and on a backdrop press', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'exits.epub', SAMPLE_EPUB, 'Dialog Exit Rules');

    const cases: Array<{
      dialog: string;
      input: string;
      open: () => Promise<void>;
      values: [string, string];
    }> = [
      {
        dialog: 'typeset-craft-dialog',
        input: 'input-chapter-top-space',
        values: ['20', '24'],
        open: async () => {
          await page.getByTestId('ribbon-tab-typeset').click();
          await page.getByTestId('btn-more-typeset-options').click();
        },
      },
      {
        dialog: 'impose-options-dialog',
        input: 'input-sheets-per-sig',
        values: ['3', '5'],
        open: async () => {
          await page.getByTestId('ribbon-tab-impose').click();
          await page.getByTestId('ribbon-impose-options').click();
        },
      },
      {
        dialog: 'signatures-dialog',
        input: 'sig-dialog-front-flyleaves',
        values: ['2', '3'],
        open: async () => {
          await page.getByTestId('ribbon-tab-impose').click();
          await page.getByTestId('ribbon-signatures-map').click();
        },
      },
    ];

    for (const c of cases) {
      const dialog = page.getByTestId(c.dialog);
      const input = page.getByTestId(c.input);
      for (const [i, exit] of (['escape', 'backdrop'] as const).entries()) {
        await c.open();
        await expect(dialog).toBeVisible();
        await input.fill(c.values[i]);
        await expect(input).toBeFocused();
        if (exit === 'escape') await page.keyboard.press('Escape');
        else await clickBackdrop(page, dialog);
        await expect(dialog, `${c.dialog} closes on ${exit}`).toBeHidden();
        await c.open();
        await expect(input, `${c.dialog} keeps the number typed before ${exit}`).toHaveValue(
          c.values[i],
        );
        await dialog.getByRole('button', { name: 'Close' }).last().click();
        await expect(dialog).toBeHidden();
      }
    }
  });

  test('typed numeric values never silently snap to step across dialogs, while steppers still step', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'numeric-snap.epub', SAMPLE_EPUB, 'Dialog Exit Rules');

    // 1. Book Options: chapter top space (step={2}) preserves off-step value 41 across blur, Enter, Escape, and reopen.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    const topSpace = page.getByTestId('input-chapter-top-space');
    await topSpace.fill('41');
    await topSpace.blur();
    await expect(topSpace).toHaveValue('41');
    await topSpace.focus();
    await page.keyboard.press('Enter');
    await expect(topSpace).toHaveValue('41');
    await page.keyboard.press('Escape');
    await expect(bookOptions).toBeHidden();

    await page.getByTestId('btn-more-typeset-options').click();
    await expect(bookOptions).toBeVisible();
    await expect(topSpace).toHaveValue('41');

    // Editing away and back to an off-step value still keeps 41 on blur.
    await topSpace.fill('42');
    await topSpace.fill('41');
    await topSpace.blur();
    await expect(topSpace).toHaveValue('41');

    // Clicking increment steps up cleanly onto the step grid, then advances by step (2); ArrowUp also steps.
    const topSpaceInc = page
      .locator('[data-q-slot="number-input"]', { has: topSpace })
      .getByRole('button', { name: /^Increase / });
    await topSpaceInc.click();
    await expect(topSpace).toHaveValue('42');
    await topSpaceInc.click();
    await expect(topSpace).toHaveValue('44');
    await topSpace.focus();
    await page.keyboard.press('ArrowUp');
    await expect(topSpace).toHaveValue('46');
    await bookOptions.getByRole('button', { name: 'Close' }).last().click();
    await expect(bookOptions).toBeHidden();

    // 2. Split into Books: target pages (step={16}, integer) clamps 9999 -> 1200, keeps 100 (not 104),
    //    and rounds typed decimals cleanly.
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    const splitDialog = page.getByTestId('split-books-dialog');
    await expect(splitDialog).toBeVisible();
    const targetPages = page.getByTestId('split-target-pages');
    await targetPages.fill('9999');
    await targetPages.blur();
    await expect(targetPages).toHaveValue('1200');
    // Editing a 4-digit value with Backspace never leaves an ambiguous grouping separator.
    await targetPages.focus();
    await page.keyboard.press('End');
    await expect(targetPages).toHaveValue('1200');
    await page.keyboard.press('Backspace');
    await targetPages.blur();
    await expect(targetPages).toHaveValue('120');
    await targetPages.fill('100');
    await targetPages.blur();
    await expect(targetPages).toHaveValue('100');
    await targetPages.fill('100.6');
    await targetPages.blur();
    await expect(targetPages).toHaveValue('101');
    await splitDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(splitDialog).toBeHidden();

    // 3. Impose Options: caliper (step={0.005}) keeps 0.108 and 0.107 (never snaps to 0.11 or 0.105).
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const impose = page.getByTestId('impose-options-dialog');
    await expect(impose).toBeVisible();
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    const caliper = page.getByTestId('input-caliper');
    await caliper.fill('0.108');
    await caliper.blur();
    await expect(caliper).toHaveValue('0.108');
    await caliper.fill('0.107');
    await caliper.blur();
    await expect(caliper).toHaveValue('0.107');
    await page.keyboard.press('Escape');
    await expect(impose).toBeHidden();

    await page.getByTestId('ribbon-impose-options').click();
    await expect(impose).toBeVisible();
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await expect(caliper).toHaveValue('0.107');

    // Stack fields and caliper stay linked both ways. Stock a book cannot save is drawn as a trial.
    const stackSheets = page.getByTestId('input-caliper-stack-sheets');
    const stackMm = page.getByTestId('input-caliper-stack-mm');
    await expect(stackMm).toHaveValue('53.5');
    await page.getByTestId('creep-mode-auto').click();
    const creep = page.getByTestId('input-creep-mm');
    const warnings = page.getByTestId('impose-options-warnings');
    const figure = page.getByTestId('impose-options-preview').locator('[aria-busy="true"]');
    await expect(creep).not.toHaveValue('0');
    await expect(figure).toHaveCount(0);
    const settled = async () => [await creep.inputValue(), await warnings.allInnerTexts()];
    const book = await settled();
    await stackSheets.fill('100');
    await stackSheets.blur();
    await stackMm.fill('60');
    await stackMm.blur();
    await expect(page.getByTestId('caliper-stack-note')).toContainText('0.04 to 0.40 mm');
    await expect(caliper).toHaveValue('0.107');
    const trial = page.getByTestId('impose-preview-trial-caliper');
    const creepCaption = page.getByTestId('impose-preview-caption');
    await expect(trial).toContainText('0.60 mm');
    const trialCreep = await creepCaption.innerText();
    // The settings keep describing the book, whose paper has not changed.
    expect(await settled()).toEqual(book);
    await page.getByTestId('impose-preview-duplex').click();
    await expect(trial).toBeHidden();
    await page.getByTestId('impose-preview-creep-tab').click();
    await expect(creepCaption).toHaveText(trialCreep);
    await stackSheets.fill('500');
    await stackSheets.blur();
    await stackMm.fill('51.5');
    await stackMm.blur();
    await expect(page.getByTestId('caliper-stack-note')).toBeHidden();
    await expect(trial).toBeHidden();
    await expect(creepCaption).not.toHaveText(trialCreep);
    await expect(caliper).toHaveValue('0.103');
    await caliper.fill('0.104');
    await caliper.blur();
    await expect(stackMm).toHaveValue('52');

    // The Duplex light table's turn edge has a 14-unit hit band and shows its hover tip reliably.
    await page.getByTestId('impose-preview-duplex').click();
    await expect(page.getByTestId('impose-preview-light-table')).toBeVisible();
    await page.getByTestId('impose-preview-turn-edge').hover();
    await expect(page.getByTestId('hover-tooltip')).toBeVisible({ timeout: 2_000 });

    await impose.getByRole('button', { name: 'Close' }).last().click();
    await expect(impose).toBeHidden();

    // A pasted decimal can be in range even when reading the separator as grouping is not.
    const paper = await openPagePaper(page);
    await page.getByTestId('select-sheet-preset-dialog').click();
    await page.getByRole('option', { name: 'Custom (mm)' }).click();
    const width = page.getByTestId('input-sheet-width-dialog');
    await width.fill('297,125');
    await width.blur();
    await expect(width).toHaveValue('297.125');
    await width.fill('298,375');
    await width.press('Enter');
    await expect(width).toHaveValue('298.375');
    await width.fill('303,125');
    await width.press('ArrowUp');
    await expect(width).toHaveValue('304');
    await width.fill('305,875');
    await width.dispatchEvent('wheel', { deltaY: -120, ctrlKey: true });
    await expect(width).toHaveValue('306');
    await width.fill('307,625');
    await page
      .locator('[data-q-slot="number-input"]', { has: width })
      .getByRole('button', { name: /^Increase / })
      .click();
    await expect(width).toHaveValue('308');

    await page.getByTestId('page-paper-close').click();
    await expect(paper).toBeHidden();
  });

  test('Apply/Save dialogs ask before discarding unsaved edits on every exit, and close at once when clean', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'guard.epub', SAMPLE_EPUB, 'Dialog Exit Rules');

    // Book Pages (live commit-on-blur): subtitle saves on blur/close with no dirty guard and returns to Book Options.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    const pageDesign = page.getByTestId('page-design-dialog');
    await expect(pageDesign).toBeVisible();
    const subtitle = page.getByTestId('page-design-subtitle-input');
    const savedSubtitle = await subtitle.inputValue();
    await subtitle.fill('Committed Subtitle');
    await pageDesign.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pageDesign).toBeHidden();
    await expect(bookOptions).toBeVisible();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    await expect(subtitle).toHaveValue('Committed Subtitle');
    await subtitle.fill(savedSubtitle);
    await pageDesign.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pageDesign).toBeHidden();
    await expect(bookOptions).toBeVisible();

    // Fonts & Ornaments: a typed craft ID asks on Escape; guard bar stays clean in Light/Dark across viewports.
    await openOptionsSection(page, 'openings');
    await page.getByTestId('book-options-open-assets').click();
    const assets = page.getByTestId('assets-dialog');
    await expect(assets).toBeVisible();
    await page.getByTestId('assets-craft-id').fill('draft-fleuron');
    await page.keyboard.press('Escape');
    await expectGuardKeeps(page, assets, page.getByTestId('assets-craft-id'), 'draft-fleuron');
    await expect(page.getByTestId('assets-craft-id')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(assets.getByTestId('dialog-dirty-guard')).toBeVisible();

    // The import's notice can still be up (the native runtime gets here quickly) and this audit is
    // about the guard bar, so it is cleared first.
    await dismissVisibleNotices(page);

    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      for (const size of [
        { width: 1366, height: 768 },
        { width: 1024, height: 768 },
        { width: 760, height: 700 },
      ]) {
        await page.setViewportSize(size);
        const audit = await auditLayout(page);
        const where = `${theme} ${size.width}x${size.height}`;
        expect(audit.contrastIssues, `${where}: contrast`).toEqual([]);
        expect(audit.clippedControls, `${where}: clipped`).toEqual([]);
        expect(audit.occludedControls, `${where}: occluded`).toEqual([]);
      }
    }
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.setViewportSize({ width: 1366, height: 860 });

    await page.keyboard.press('Escape');
    await expect(assets.getByTestId('dialog-dirty-guard')).toBeHidden();
    await dismissButton(assets).click();
    await discardFromGuard(assets);
    await expect(bookOptions).toBeVisible();
    await openOptionsSection(page, 'openings');
    await page.getByTestId('book-options-open-assets').click();
    await expect(page.getByTestId('assets-craft-id')).toHaveValue('');
    await assets.getByRole('button', { name: 'Close' }).click();
    await expect(assets).toBeHidden();
    await expect(bookOptions).toBeVisible();
    await bookOptions.getByRole('button', { name: 'Close' }).click();
    await expect(bookOptions).toBeHidden();

    // Illustrations (live commit-on-blur): caption commits cleanly on close with no dirty guard.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const images = page.getByTestId('images-dialog');
    await expect(images).toBeVisible();
    const caption = page.getByTestId('image-caption-input');
    const savedCaption = await caption.inputValue();
    await caption.fill('Committed caption');
    await images.getByRole('button', { name: 'Close' }).click();
    await expect(images).toBeHidden();
    await page.getByTestId('ribbon-open-images').click();
    await expect(caption).toHaveValue('Committed caption');
    await caption.fill(savedCaption);
    await images.getByRole('button', { name: 'Close' }).click();
    await expect(images).toBeHidden();

    // Impose Options (hybrid): a refused custom signatures draft asks on Close and on a backdrop
    // press; a valid draft commits on close instead.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const impose = page.getByTestId('impose-options-dialog');
    await expect(impose).toBeVisible();
    const customSigs = page.getByTestId('input-custom-signatures');
    await customSigs.fill('4, x');
    await impose.getByRole('button', { name: 'Close' }).click();
    await expectGuardKeeps(page, impose, customSigs, '4, x');
    await clickBackdrop(page, impose);
    await discardFromGuard(impose);
    await page.getByTestId('ribbon-impose-options').click();
    await expect(customSigs).toHaveValue('');
    await customSigs.fill('4, 4');
    await impose.getByRole('button', { name: 'Close' }).click();
    await expect(impose).toBeHidden();
    await page.getByTestId('ribbon-impose-options').click();
    await expect(customSigs).toHaveValue('4, 4');
    await customSigs.fill('');
    await customSigs.press('Enter');
    await impose.getByRole('button', { name: 'Close' }).click();
    await expect(impose).toBeHidden();

    // Signatures Map asks first while an entry is refused, with the same bar: Keep editing stays
    // on the entry; Discard drops it and opens the Map, so a jump from the Map never loses one.
    // A valid entry applies on the way to the Map without a question.
    const signaturesMap = page.getByTestId('signatures-dialog');
    const openMap = page.getByTestId('impose-options-open-signatures-map');
    await page.getByTestId('ribbon-impose-options').click();
    await customSigs.fill('4, x');
    await openMap.click();
    await expectGuardKeeps(page, impose, customSigs, '4, x');
    await expect(signaturesMap).toBeHidden();
    await openMap.click();
    await discardFromGuard(impose);
    await expect(signaturesMap).toBeVisible();
    await signaturesMap.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(impose).toBeVisible();
    await expect(customSigs).toHaveValue('');
    await customSigs.fill('4, 4');
    await openMap.click();
    await expect(signaturesMap).toBeVisible();
    await signaturesMap.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(impose).toBeVisible();
    await expect(customSigs).toHaveValue('4, 4');
    await customSigs.fill('');
    await customSigs.press('Enter');
    await impose.getByRole('button', { name: 'Close' }).click();
    await expect(impose).toBeHidden();

    // Rename Node (pure form): Cancel and Escape ask; Discard leaves the tree unchanged.
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-rename-node').click();
    const rename = page.getByTestId('rename-node-dialog');
    await expect(rename).toBeVisible();
    await rename.getByRole('button', { name: 'Cancel' }).click();
    await expect(rename, 'an untouched form closes at once').toBeHidden();
    await page.getByTestId('ribbon-rename-node').click();
    const renameTitle = page.getByTestId('rename-node-title');
    await renameTitle.fill('Draft Rename');
    const cancelRename = rename.getByRole('button', { name: 'Cancel' });
    await cancelRename.focus();
    await page.keyboard.down('Enter');
    await expect(rename.getByTestId('dialog-dirty-keep')).toBeFocused();
    await page.keyboard.down('Enter');
    await page.keyboard.up('Enter');
    await expect(rename.getByTestId('confirm-rename-node')).toHaveCount(0);
    await expectGuardKeeps(page, rename, renameTitle, 'Draft Rename');
    await expect(cancelRename).toBeFocused();
    await page.keyboard.press('Escape');
    await discardFromGuard(rename);
    await expect(page.getByTestId('left-pane')).not.toContainText('Draft Rename');

    // Group Nodes: Cancel asks.
    await page.getByTestId('ribbon-group-nodes').click();
    const group = page.getByTestId('group-nodes-dialog');
    await expect(group).toBeVisible();
    await page.getByTestId('group-title-input').fill('Draft Part');
    await group.getByRole('button', { name: 'Cancel' }).click();
    await discardFromGuard(group);
    await expect(page.getByTestId('left-pane')).not.toContainText('Draft Part');

    // Split into Books: untouched closes at once; renaming a book triggers the dirty guard on Cancel/Escape.
    await page.getByTestId('ribbon-split-books').click();
    const splits = page.getByTestId('split-books-dialog');
    await expect(splits).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(splits, 'an untouched form closes at once').toBeHidden();
    await page.getByTestId('ribbon-split-books').click();
    await expect(splits).toBeVisible();
    await page.getByTestId('split-rename-1').click();
    const splitTitle = splits.getByRole('textbox', { name: 'Book title', exact: true });
    await splitTitle.fill('Draft Book');
    await splitTitle.press('Enter');
    await splits.getByRole('button', { name: 'Cancel' }).click();
    await expect(splits.getByTestId('dialog-dirty-guard')).toBeVisible();
    await splits.getByTestId('dialog-dirty-keep').click();
    await expect(splits).toBeVisible();
    await splits.getByRole('button', { name: 'Cancel' }).click();
    await discardFromGuard(splits);
    await page.getByTestId('ribbon-split-books').click();
    await expect(page.getByTestId('split-book-1')).not.toContainText('Draft Book');
    await splits.getByRole('button', { name: 'Cancel' }).click();
    await expect(splits).toBeHidden();
  });

  test('a field note waits until the click under it has landed, at Web wide, Web tight and Phone', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'notes.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const impose = page.getByTestId('impose-options-dialog');
    await expect(impose).toBeVisible();
    const customSigs = page.getByTestId('input-custom-signatures');
    const note = page.getByTestId('custom-sigs-error');
    const openMap = page.getByTestId('impose-options-open-signatures-map');

    for (const screen of [
      { name: 'Web wide', width: 1366, height: 768 },
      { name: 'Web tight', width: 1024, height: 768 },
      { name: 'Phone', width: 390, height: 844 },
    ]) {
      await page.setViewportSize({ width: screen.width, height: screen.height });
      // Leaving the field for the button below refuses the entry, so its note is due.
      await customSigs.fill('4, x');
      await openMap.scrollIntoViewIfNeeded();
      const row = impose.getByTestId('impose-gathering-banner');
      const rowBefore = await row.boundingBox();
      const before = await openMap.boundingBox();
      expect(rowBefore, screen.name).not.toBeNull();
      expect(before, screen.name).not.toBeNull();
      await page.mouse.move(before!.x + before!.width / 2, before!.y + before!.height / 2);
      await page.mouse.down();
      await expect(customSigs, screen.name).not.toBeFocused();
      await expect(note, `${screen.name}: no note while the press is down`).toHaveCount(0);
      expect(await row.boundingBox(), `${screen.name}: the row stays put`).toEqual(rowBefore);
      const after = await openMap.boundingBox();
      expect(after, screen.name).not.toBeNull();
      // Chromium can round a transformed edge a few ten-thousandths of a pixel differently.
      for (const axis of ['x', 'width', 'height'] as const) {
        expect(after![axis], `${screen.name}: the button keeps its ${axis}`).toBeCloseTo(before![axis], 2);
      }
      // Allow only the button's 1px :active press-shift transform while proving no layout shift.
      expect(after!.y, `${screen.name}: the button stays under the pointer`).toBeGreaterThanOrEqual(
        before!.y,
      );
      expect(after!.y, `${screen.name}: the button stays under the pointer`).toBeLessThanOrEqual(
        before!.y + 1.05,
      );
      await page.mouse.up();
      // The click landed on the button (it asks before leaving the refused entry), then the note shows.
      await expectGuardKeeps(page, impose, customSigs, '4, x');
      await expect(note, screen.name).toBeVisible();
      await customSigs.fill('');
      await customSigs.press('Enter');
      await expect(note, screen.name).toHaveCount(0);
    }

    await page.setViewportSize({ width: 1366, height: 768 });
    await impose.getByRole('button', { name: 'Close' }).click();
    await expect(impose).toBeHidden();
  });

  test('Style Presets and Replace Source ask before dropping typed or picked input on every exit', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'drafts.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
    await page.getByTestId('ribbon-tab-file').click();

    /** Each exit a person can take from a dialog; every one must reach the guard. */
    const exits: Array<[string, (dialog: Locator) => Promise<void>]> = [
      ['footer Cancel', (dialog) => dialog.getByRole('button', { name: 'Cancel' }).click()],
      ['header dismiss', (dialog) => dismissButton(dialog).click()],
      ['Escape', () => page.keyboard.press('Escape')],
      ['backdrop', (dialog) => clickBackdrop(page, dialog)],
    ];
    const expectEveryExitAsks = async (dialog: Locator, draftKept: () => Promise<void>) => {
      for (const [name, exit] of exits) {
        await exit(dialog);
        await expect(dialog.getByTestId('dialog-dirty-guard'), name).toBeVisible();
        await dialog.getByTestId('dialog-dirty-keep').click();
        await expect(dialog, name).toBeVisible();
        await draftKept();
      }
      await page.keyboard.press('Escape');
      await discardFromGuard(dialog);
    };

    // Style Presets: the typed name and description are the export draft.
    const preset = page.getByTestId('preset-dialog');
    const name = page.getByTestId('preset-export-name');
    const description = page.getByTestId('preset-export-description');
    await page.getByTestId('ribbon-style-presets').click();
    await expect(preset).toBeVisible();
    const openedName = await name.inputValue();
    await page.keyboard.press('Escape');
    await expect(preset, 'an untouched form closes at once').toBeHidden();
    await page.getByTestId('ribbon-style-presets').click();
    await name.fill('House Octavo');
    await description.fill('Draft description');
    const cancelPreset = preset.getByTestId('preset-dialog-close');
    await cancelPreset.click();
    await expect(preset.getByTestId('dialog-dirty-keep')).toBeFocused();
    await expect(preset.getByTestId('preset-export-submit')).toHaveCount(0);
    await page.keyboard.down('Escape');
    await expect(cancelPreset).toBeFocused();
    await page.keyboard.down('Escape');
    await page.keyboard.up('Escape');
    await expect(cancelPreset).toBeFocused();
    await expectEveryExitAsks(preset, async () => {
      await expect(name).toHaveValue('House Octavo');
      await expect(description).toHaveValue('Draft description');
    });
    await page.getByTestId('ribbon-style-presets').click();
    await expect(name).toHaveValue(openedName);
    await expect(description).toHaveValue('');
    await preset.getByRole('button', { name: 'Cancel' }).click();
    await expect(preset).toBeHidden();

    // Replace Source: a picked manuscript, staged but not applied, is the draft.
    const replace = page.getByTestId('replace-source-dialog');
    await page.getByTestId('ribbon-replace-source').click();
    await expect(replace).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(replace, 'an untouched form closes at once').toBeHidden();
    await page.getByTestId('ribbon-replace-source').click();
    await page.getByTestId('replace-source-input').setInputFiles({
      name: 'revised.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('replace-source-preview')).toBeVisible({ timeout: 20_000 });
    await expectEveryExitAsks(replace, async () => {
      await expect(replace).toContainText('revised.epub');
    });
    await page.getByTestId('ribbon-replace-source').click();
    await expect(replace).not.toContainText('revised.epub');
    await page.keyboard.press('Escape');
    await expect(replace).toBeHidden();
  });

  test('Enter in the title field saves Rename Node and Group Nodes, and does nothing while the form cannot save', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'enter.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
    await page.getByTestId('ribbon-tab-structure').click();
    const tree = page.getByTestId('literary-tree');

    // Rename Node: Enter on an unchanged or an empty title keeps the dialog open and saves nothing.
    await page.getByTestId('ribbon-rename-node').click();
    const rename = page.getByTestId('rename-node-dialog');
    const renameTitle = page.getByTestId('rename-node-title');
    await expect(rename).toBeVisible();
    const originalTitle = await renameTitle.inputValue();
    await renameTitle.press('Enter');
    await expect(page.getByTestId('confirm-rename-node')).toBeDisabled();
    await expect(rename).toBeVisible();
    await renameTitle.fill('   ');
    await renameTitle.press('Enter');
    await expect(page.getByTestId('confirm-rename-node')).toBeDisabled();
    await expect(rename).toBeVisible();
    await expect(tree).toContainText(originalTitle);
    // Enter on a new title saves it and closes the dialog.
    await renameTitle.fill('Saved With Enter');
    await renameTitle.press('Enter');
    await expect(rename).toBeHidden();
    await expect(tree).toContainText('Saved With Enter');
    await expect(tree).not.toContainText(originalTitle);

    // Group Nodes: Enter on an empty title keeps the dialog open; with a title it applies.
    await page.getByTestId('ribbon-group-nodes').click();
    const group = page.getByTestId('group-nodes-dialog');
    await expect(group).toBeVisible();
    await page.locator('[data-testid^="group-member-"]').nth(2).click();
    await page.getByTestId('btn-fill-group-range').click();
    const groupTitle = page.getByTestId('group-title-input');
    await groupTitle.fill('');
    await groupTitle.press('Enter');
    await expect(page.getByTestId('confirm-group-nodes')).toBeDisabled();
    await expect(group).toBeVisible();
    await groupTitle.fill('Part By Enter');
    await groupTitle.press('Enter');
    await expect(group).toBeHidden();
    await expect(tree).toContainText('Part By Enter');
  });

  test('Custom Pages opened from Book Options returns there; opened from the canvas it returns to the canvas', async ({
    page,
  }) => {
    const studio = await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'return.epub', SAMPLE_EPUB, 'Dialog Exit Rules');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    const pageDesign = page.getByTestId('page-design-dialog');
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    await expect(pageDesign).toBeVisible();
    await expect(bookOptions).toBeHidden();

    // Switching pages in the Book Pages rail keeps the way back.
    await page.getByTestId('book-pages-card-end').click();
    await page.getByTestId('book-pages-card-title').click();
    await page.keyboard.press('Escape');
    await expect(pageDesign).toBeHidden();
    await expect(bookOptions).toBeVisible();

    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    await pageDesign.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(bookOptions).toBeVisible();
    await bookOptions.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookOptions).toBeHidden();

    // From the canvas, Close returns to the canvas.
    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 60_000 });
    await page.getByTestId('btn-customize-special-page').click();
    await expect(pageDesign).toBeVisible();
    await pageDesign.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pageDesign).toBeHidden();
    await expect(bookOptions).toBeHidden();
  });

  test('workspace, inspector, Smart Typography, and craft dialogs keep WCAG AA contrast in Light and Dark themes', async ({
    page,
  }) => {
    // Reduced motion zeroes color transitions (global.css) so theme audits never need fixed sleeps.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const expectZeroContrast = async (where: string) => {
      for (const theme of ['light', 'dark'] as const) {
        await page.evaluate((t) => {
          document.documentElement.dataset.theme = t;
        }, theme);
        await page.evaluate(
          () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
        );
        const audit = await auditLayout(page);
        expect(audit.contrastIssues, `${where} (${theme}): contrast`).toEqual([]);
      }
      await page.evaluate(() => {
        document.documentElement.dataset.theme = 'light';
      });
    };

    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Studio main workspace: selected tree row with word counts, ribbon, StatusBar warnings,
    // and Craft Inspector on Image DPI & Layout & Binding.
    await page.locator('[data-testid^="tree-node-"]').filter({ hasText: /Chapter 1:/ }).first().click();
    await expect(page.getByTestId('status-warnings')).toBeVisible();
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();

    const imagesHead = page.getByTestId('inspector-tab-images');
    if ((await imagesHead.getAttribute('aria-expanded')) !== 'true') await imagesHead.click();
    await expectZeroContrast('studio + inspector (image dpi)');
    const warningsHead = page.getByTestId('inspector-tab-warnings');
    if ((await warningsHead.getAttribute('aria-expanded')) !== 'true') await warningsHead.click();
    await expectZeroContrast('studio + inspector (layout & binding)');
    await page.getByTestId('craft-inspector-close').click();
    await expect(page.getByTestId('craft-inspector')).toBeHidden();

    // 2. Text view + Smart Typography side panel (diffs & rule counts).
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smartPanel = page.getByTestId('smart-typography-dialog');
    await expect(smartPanel).toBeVisible();
    await expect(smartPanel.locator('[data-testid^="diff-card-"]').first()).toBeVisible({
      timeout: 20_000,
    });
    await expectZeroContrast('text view + smart typography');
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(smartPanel).toHaveCount(0);

    // 3. Book Options dialog (including "Live Preview" label on workbench).
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    await expect(page.getByTestId('book-options-preview')).toBeVisible();
    await expectZeroContrast('book options dialog');
    await bookOptions.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookOptions).toBeHidden();

    // 4. Illustrations Studio (DPI badges inside selected rail items + warning hints).
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const images = page.getByTestId('images-dialog');
    await expect(images).toBeVisible();
    await expectZeroContrast('illustrations studio');
    await images.getByRole('button', { name: 'Close' }).click();
    await expect(images).toBeHidden();

    // 4b. Book Pages dialog.
    await page.getByTestId('ribbon-book-pages').click();
    const bookPages = page.getByTestId('page-design-dialog');
    await expect(bookPages).toBeVisible();
    await expectZeroContrast('book pages dialog');
    await bookPages.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(bookPages).toBeHidden();

    // 5. Impose Options dialog.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const impose = page.getByTestId('impose-options-dialog');
    await expect(impose).toBeVisible();
    await expectZeroContrast('impose options dialog');
    await impose.getByRole('button', { name: 'Close' }).click();
    await expect(impose).toBeHidden();

    // 6. Signatures Map dialog.
    await page.getByTestId('ribbon-signatures-map').click();
    const signatures = page.getByTestId('signatures-dialog');
    await expect(signatures).toBeVisible();
    await expectZeroContrast('signatures map dialog');
    await signatures.getByRole('button', { name: 'Close' }).click();
    await expect(signatures).toBeHidden();

    // 7. Split into Books and Group Nodes dialogs (volume bar + chapter rows + word counts).
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    const splits = page.getByTestId('split-books-dialog');
    await expect(splits).toBeVisible();
    await expectZeroContrast('split into books dialog');
    await splits.getByRole('button', { name: 'Cancel' }).click();
    await expect(splits).toBeHidden();

    await page.getByTestId('ribbon-group-nodes').click();
    const group = page.getByTestId('group-nodes-dialog');
    await expect(group).toBeVisible();
    await expectZeroContrast('group nodes dialog');
    await group.getByRole('button', { name: 'Cancel' }).click();
    await expect(group).toBeHidden();
  });
});
