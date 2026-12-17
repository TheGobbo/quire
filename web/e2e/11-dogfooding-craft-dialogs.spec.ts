import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf, buildSamplePng, loadGrandChronicleEpub } from './fixtures';
import {
  closeTutorialGuide,
  dismissVisibleNotices,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openOptionsSection,
  openStudio,
  startTutorialFromWelcome,
} from './helpers';

const TUTORIAL_EPUB = readFileSync(
  resolve(dirname(fileURLToPath(import.meta.url)), '../public/samples/canterville-ghost.epub'),
);

const GRAND_CHRONICLE = loadGrandChronicleEpub();

type TipWatchWindow = Window & { __tipWatch?: { observer: MutationObserver; shown: string[] } };

/**
 * Runs `move`, then watches the page for `ms` (past the tip delay) and fails if a hover tip showed
 * at any moment, even one that came and went between two checks. A tip already up when the watch
 * starts may close; only a tip that opens or changes text counts.
 */
async function expectNoTipWhile(page: Page, move: () => Promise<void>, ms = 1_000) {
  await page.evaluate(() => {
    const win = window as TipWatchWindow;
    win.__tipWatch?.observer.disconnect();
    const shown: string[] = [];
    const tipOf = (node: Node) => {
      const el = node instanceof Element ? node : node.parentElement;
      return (
        el?.closest('[data-testid="hover-tooltip"]') ?? el?.querySelector('[data-testid="hover-tooltip"]') ?? null
      );
    };
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        const nodes = record.type === 'childList' ? [...record.addedNodes] : [record.target];
        for (const node of nodes) {
          const tip = tipOf(node);
          if (tip) shown.push(tip.textContent ?? '');
        }
      }
    });
    observer.observe(document.documentElement, { childList: true, characterData: true, subtree: true });
    win.__tipWatch = { observer, shown };
  });
  await move();
  const shown = await page.evaluate(
    (watchMs) =>
      new Promise<string[]>((resolve) => {
        window.setTimeout(() => {
          const watch = (window as TipWatchWindow).__tipWatch!;
          watch.observer.disconnect();
          resolve(watch.shown);
        }, watchMs);
      }),
    ms,
  );
  expect(shown).toEqual([]);
  await expect(page.getByTestId('hover-tooltip')).toHaveCount(0);
}

async function expectClearTip(page: Page, control: Locator, protectedAreas: string) {
  await control.hover();
  const tip = page.getByTestId('hover-tooltip');
  await expect(tip).toBeVisible();
  await expect(tip).toHaveText((await control.getAttribute('data-q-tip'))!);
  const collisions = await tip.evaluate((el, selectors) => {
    const r = el.getBoundingClientRect();
    const hits: string[] = [];
    if (r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight) hits.push('viewport');
    for (const node of document.querySelectorAll<HTMLElement>(selectors)) {
      const box = node.getBoundingClientRect();
      if (
        Math.max(r.left, box.left) < Math.min(r.right, box.right) &&
        Math.max(r.top, box.top) < Math.min(r.bottom, box.bottom)
      ) {
        hits.push(node.dataset.testid ?? node.tagName);
      }
    }
    return hits;
  }, protectedAreas);
  expect(collisions, control.toString()).toEqual([]);
}

const BOILERPLATE_AND_SCENE_EPUB = buildSampleEpub({
  title: 'The Bindery Manual',
  chapters: 3,
  paragraphsPerChapter: 6,
  includeBoilerplate: true,
  includeSceneBreaks: true,
});

const BIG_PDF_300 = buildSamplePdf({
  pages: 300,
  widthMm: 148,
  heightMm: 210,
  title: 'Giant Compendium',
});

const TINY_SVG_ORNAMENT = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 24"><path d="M4 12 L40 2 L76 12 L40 22 Z" fill="#9c3626"/></svg>',
  'utf8',
);

const FULL_PAGE_SVG = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 148 210"><rect width="148" height="210" fill="#1e1b18"/><circle cx="74" cy="105" r="42" fill="#e8dcc8"/></svg>',
  'utf8',
);

test.describe('Craft Dialogs, Previews, Custom Pages & Perf Coalescing', () => {
  test('Exclude Boilerplate disables once excluded, excluded banner dismisses while staying in Craft Inspector, and rapid Hyphenate clicks stay responsive', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'bindery-manual.epub',
      BOILERPLATE_AND_SCENE_EPUB,
      'The Bindery Manual',
    );

    // 1. Structure > Exclude Boilerplate is disabled (not hidden, so the ribbon never reflows) on
    //    import because auto-detected boilerplate (Table of Contents + Project Gutenberg License)
    //    is already excluded.
    await page.getByTestId('ribbon-tab-structure').click();
    const excludeCommand = page.getByTestId('ribbon-exclude-boilerplate');
    await expect(excludeCommand).toBeDisabled();
    await expect(page.getByTestId('boilerplate-count-badge')).toHaveCount(0);

    // 2. Selecting an excluded boilerplate chapter shows dismissible yellow banner (×) AND lists it in Craft Inspector
    const excludedNode = page
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Table of Contents/i })
      .first();
    await excludedNode.click();
    const banner = page.getByTestId('excluded-chapter-banner');
    await expect(banner).toBeVisible({ timeout: 15_000 });

    // Re-include it -> Exclude Boilerplate enables with a count badge; run it -> disabled again.
    await page.getByTestId('btn-reinclude-chapter').click();
    await expect(excludeCommand).toBeEnabled({ timeout: 15_000 });
    await expect(page.getByTestId('boilerplate-count-badge')).toHaveText('1');
    await excludeCommand.click();
    await expect(excludeCommand).toBeDisabled({ timeout: 15_000 });
    await expect(page.getByTestId('boilerplate-count-badge')).toHaveCount(0);

    // Re-select the excluded chapter, dismiss the yellow banner with ×, and confirm it remains in Craft Inspector
    await excludedNode.click();
    await expect(banner).toBeVisible({ timeout: 15_000 });
    await page.getByTestId('btn-dismiss-excluded-banner').click();
    await expect(banner).toHaveCount(0);

    // Craft Inspector → Warnings still lists the excluded chapter warning after dismissal
    await page.getByTestId('status-inspector-toggle').click();
    const warningsHead = page.getByTestId('inspector-tab-warnings');
    if ((await warningsHead.getAttribute('aria-expanded')) !== 'true') {
      await warningsHead.click();
    }
    await expect(page.getByTestId('craft-inspector')).toContainText(/excluded from printed books/i);
    await page.getByTestId('status-inspector-toggle').click();

    // 3. Hammering Typeset > Hyphenate 11 times rapidly stays snappy (optimistic + coalesced, no queue freeze)
    await page.getByTestId('ribbon-tab-typeset').click();
    const hyphSwitch = page.getByTestId('switch-hyphenate');
    const initialChecked = await hyphSwitch.getAttribute('aria-checked');
    const t0 = Date.now();
    for (let i = 0; i < 11; i++) {
      await hyphSwitch.click();
    }
    const elapsedMs = Date.now() - t0;
    expect(elapsedMs).toBeLessThan(3500);
    const expectedAfterOdd = initialChecked === 'true' ? 'false' : 'true';
    await expect(hyphSwitch).toHaveAttribute('aria-checked', expectedAfterOdd);
  });

  test('Auto-Split into physical Book folders, a grouped narrative Book previews its half-title divider directly, customize pages via external artwork, and Book Options shows live headers, ornament image, aligned Drop Cap & smart TOC', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Split the chronicle into physical books (~120 pp each): one sidebar folder per book
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-split-books').click();
    await expect(page.getByTestId('split-books-dialog')).toBeVisible();
    await page.getByTestId('split-target-pages').fill('120');
    await page.getByTestId('split-target-pages').blur();
    await page.getByTestId('split-suggest').click();
    await page.getByTestId('confirm-split-books').click();
    await expect(page.getByTestId('split-books-dialog')).toBeHidden({ timeout: 20_000 });
    await expect(page.getByTestId('book-folder-1')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('book-folder-2')).toBeVisible();

    // Group Chapters 1–2 into a narrative "Book 1" container through the Group dialog
    await page
      .getByTestId('book-tree-1')
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Chapter 1:/ })
      .first()
      .click();
    await page.getByTestId('ribbon-group-nodes').click();
    const groupDialog = page.getByTestId('group-nodes-dialog');
    await expect(groupDialog).toBeVisible();
    const ch2TestId = await page
      .getByTestId('book-tree-1')
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Chapter 2:/ })
      .first()
      .getAttribute('data-testid');
    const ch2Id = ch2TestId!.replace('tree-node-', '');
    await page.getByTestId(`group-member-${ch2Id}`).click();
    await page.getByTestId('group-kind-select').click();
    await page.getByRole('option', { name: 'Book (narrative)' }).click();
    await page.getByTestId('group-title-input').fill('Book 1');
    await page.getByTestId('confirm-group-nodes').click();
    await expect(groupDialog).toBeHidden({ timeout: 15_000 });

    // 2. Clicking the "Book 1" container previews its printed half-title divider page directly (no full compile!)
    const book1Node = page
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /^Book 1\b/i })
      .first();
    await expect(book1Node).toBeVisible({ timeout: 15_000 });
    await book1Node.getByText('Book 1', { exact: true }).click();
    await expect(page.getByTestId('divider-preview-banner')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // 3. Customize the Book 1 divider page with external SVG artwork via Page Design dialog
    await page.getByTestId('btn-customize-divider-page').click();
    const pageDialog = page.getByTestId('page-design-dialog');
    await expect(pageDialog).toBeVisible();
    await page.getByTestId('page-design-file-input').setInputFiles({
      name: 'book1-divider.svg',
      mimeType: 'image/svg+xml',
      buffer: FULL_PAGE_SVG,
    });
    await expect(page.getByTestId('book-pages-artwork-frame')).toBeVisible({ timeout: 15_000 });
    await pageDialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pageDialog).toBeHidden();

    // 4. Upload a scene-break ornament and verify Book Options renders the real ornament image,
    //    toggles Headers visibly on Body Spread, aligns Drop Cap Lines & Gap, and defaults TOC depth to 2!
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(page.getByTestId('assets-dialog')).toBeVisible();
    await page.getByTestId('assets-ornament-file').setInputFiles({
      name: 'hat-fleuron.svg',
      mimeType: 'image/svg+xml',
      buffer: TINY_SVG_ORNAMENT,
    });
    await expect(page.getByTestId('asset-thumb-ornaments-hat-fleuron')).toBeVisible({
      timeout: 15_000,
    });
    await page.getByTestId('assets-dialog').getByRole('button', { name: 'Close' }).click();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOpt = page.getByTestId('typeset-craft-dialog');
    await expect(bookOpt).toBeVisible();

    // Enable Drop Cap -> Lines & Gap stack on one shared left control edge under the Drop Cap field
    await openOptionsSection(page, 'openings');
    await page.getByTestId('select-drop-cap').click();
    await page.getByRole('option', { name: /Typographic/i }).click();
    const linesBox = await page.getByTestId('input-drop-cap-lines').boundingBox();
    const gapBox = await page.getByTestId('input-drop-cap-gap').boundingBox();
    expect(linesBox && gapBox).toBeTruthy();
    expect(Math.abs(linesBox!.x - gapBox!.x)).toBeLessThanOrEqual(2);
    expect(gapBox!.y).toBeGreaterThan(linesBox!.y);

    // Select custom ornament -> renders real <img> in preview & reveals Ornament height control
    await page.getByTestId('select-scene-break-ornament').click();
    await page.getByRole('option', { name: 'hat-fleuron' }).click();
    await expect(page.getByTestId('input-scene-break-height')).toBeVisible();
    await expect(page.getByTestId('book-preview-ornament-img')).toBeVisible({ timeout: 10_000 });

    // Toggling Running headers switches to Body Spread and visibly toggles headers on the spread
    await openOptionsSection(page, 'heads');
    await expect(page.getByTestId('book-preview-running-header-left')).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('book-preview-running-header-left')).toHaveCount(0);
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('book-preview-running-header-left')).toBeVisible();

    // Enabling TOC on a grouped book automatically selects Level 2 (Books & Chapters)
    await openOptionsSection(page, 'pages');
    await page.getByTestId('switch-toc-enabled').click();
    await expect(page.getByTestId('select-toc-depth')).toContainText(/2: Books & Chapters/i);

    // Enable End-of-Volume page
    await page.getByTestId('switch-end-page').click();
    await bookOpt.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookOpt).toBeHidden();

    // 5. Compile volume & double-click Title Page (page 1) -> opens Page Design dialog!
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 40_000 });
    await expect(page.getByTestId('btn-customize-special-page')).toBeVisible();
    await page.getByTestId('spread-page-1').dblclick();
    await expect(page.getByTestId('page-design-dialog')).toBeVisible();
    await page.getByTestId('page-design-dialog').getByRole('button', { name: 'Close', exact: true }).click();
    await expect(page.getByTestId('page-design-dialog')).toBeHidden();

    // An open Edit Review group row inside "Book 1" keeps its container path tip.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    const smart = page.getByTestId('smart-typography-dialog');
    await expect(smart.getByTestId('edit-totals')).toContainText(/changes/, { timeout: 30_000 });
    const nestedGroup = smart.getByTestId(/^edit-group-\d+$/).filter({ hasText: 'Chapter 1: The Guildhall Apprentice' });
    const path = 'Book 1 › Chapter 1: The Guildhall Apprentice';
    await expect(nestedGroup).toHaveAttribute('data-q-tip', path);
    if ((await nestedGroup.getAttribute('aria-expanded')) !== 'true') {
      await nestedGroup.click();
    }
    await expect(nestedGroup).toHaveAttribute('aria-expanded', 'true');
    await page.mouse.move(0, 0);
    await nestedGroup.hover();
    await expect(page.getByTestId('hover-tooltip')).toHaveText(path, { timeout: 2_000 });
    await page.keyboard.press('Escape');
    await expect(smart).toBeHidden();
  });

  test('Imposition Options disables Single Booklet above 64 sheets, previews Front/Back/Signatures, and Signatures Map toggles uniform 4-sheet signatures without flicker', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importPdfFromWelcome(page, 'giant-300.pdf', BIG_PDF_300, 'Giant Compendium');

    // 300 pages in Folio (4 pp/sheet) = 75 sheets (> 64 booklet ceiling!)
    await page.getByTestId('ribbon-tab-impose').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });

    // 1. Imposition & Sewing Options: Single Booklet is disabled (> 64 sheet limit), Front/Back/Signatures preview tabs work
    await page.getByTestId('ribbon-impose-options').click();
    const impDialog = page.getByTestId('impose-options-dialog');
    await expect(impDialog).toBeVisible();

    await page.getByTestId('impose-preview-sheet').click();
    const sideToggle = page.getByTestId('impose-preview-side');
    await sideToggle.click();
    await expect(sideToggle).toHaveAttribute('aria-pressed', 'true');
    await page.getByTestId('impose-preview-duplex').click();
    await expect(page.getByTestId('impose-preview-light-table')).toBeVisible();
    await page.getByTestId('impose-preview-turn-edge').hover();
    await expect(page.getByTestId('hover-tooltip')).toBeVisible({ timeout: 2_000 });
    await page.getByTestId('impose-preview-folding').click();
    await expect(page.getByTestId('impose-options-preview')).toContainText(/Signatures/i);
    await page.getByTestId('impose-preview-sheet').click();
    await sideToggle.click();
    await expect(sideToggle).toHaveAttribute('aria-pressed', 'false');

    await page.getByTestId('select-sig-preset').click();
    const bookletOpt = page.getByRole('option', { name: /Single Booklet/i });
    await expect(bookletOpt).toHaveAttribute('aria-disabled', 'true');
    await page.keyboard.press('Escape');
    await impDialog.getByRole('button', { name: 'Close' }).click();

    // 2. Signatures Map Dialog: toggling Uniform signatures ON turns 75 sheets (19 sigs ending in 3 sheets)
    //    into uniform 4-sheet signatures (19 × 4 = 76 sheets) WITHOUT flashing BusyOverlay while open!
    await page.getByTestId('status-open-signatures-map').click();
    const sigDialog = page.getByTestId('signatures-dialog');
    await expect(sigDialog).toBeVisible();
    const lastRow = page.getByTestId('sig-dialog-row-19');
    await expect(lastRow).toContainText('3 sheets');

    await page.getByTestId('sig-dialog-uniform-sigs').click();
    await expect(lastRow).toContainText('4 sheets', { timeout: 10_000 });
    // Still open with zero busy overlay flicker
    await expect(page.getByTestId('busy-overlay')).toHaveCount(0);

    await sigDialog.getByRole('button', { name: 'Close' }).click();
    await expect(sigDialog).toBeHidden();

    // 3. A 64-page signature (16 folio sheets) keeps its page squares on one line: all rows are
    //    the same height, none wraps.
    //    Sheets per signature lives in Impose & Sewing Options; typing it shows the preset it
    //    matches (Custom when none does).
    await page.getByTestId('ribbon-impose-options').click();
    await expect(impDialog).toBeVisible();
    const sheetsPerSig = page.getByTestId('input-sheets-per-sig');
    await sheetsPerSig.fill('16');
    await sheetsPerSig.press('Enter');
    await expect(page.getByTestId('select-sig-preset')).toHaveText(/Custom/);
    await impDialog.getByRole('button', { name: 'Close' }).click();
    await expect(impDialog).toBeHidden();
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(sigDialog).toBeVisible();
    await expect(page.getByTestId('sig-dialog-row-1')).toContainText('16 sheets', { timeout: 10_000 });
    const rowHeights = await sigDialog
      .locator('[data-testid^="sig-dialog-row-"]')
      .evaluateAll((rows) => rows.map((r) => Math.round(r.getBoundingClientRect().height)));
    expect(rowHeights.length).toBeGreaterThan(1);
    expect(new Set(rowHeights).size).toBe(1);
    await sigDialog.getByRole('button', { name: 'Close' }).click();
    await expect(sigDialog).toBeHidden();
  });

  test('Text View allows Keep with next on scene breaks (* * *) and Settings defaults MCP to Codex', async ({
    page,
  }, testInfo) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'manual.epub',
      BOILERPLATE_AND_SCENE_EPUB,
      'The Bindery Manual',
    );

    // Open Chapter 1 in Text View and verify Keep with next button works directly on the * * * scene break!
    await page
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Chapter 1/i })
      .first()
      .click();
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible({ timeout: 15_000 });
    const sceneBreakCard = page
      .locator('[data-testid^="block-card-"]')
      .filter({ hasText: /\*\s*\*\s*\*/ })
      .first();
    await expect(sceneBreakCard).toBeVisible({ timeout: 15_000 });
    await sceneBreakCard.scrollIntoViewIfNeeded();
    await sceneBreakCard.hover();
    const kwnBtn = sceneBreakCard.locator('[data-testid^="keep-with-next-"]');
    await expect(kwnBtn).toBeVisible();
    await kwnBtn.click();
    await expect(kwnBtn).toHaveAttribute('data-q-tip', /Keep with next is ON/i);

    // Settings dialog: in Local Native mode, MCP defaults to Codex and Custom Theme CSS controls are visible
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    if (testInfo.project.name === 'local-native') {
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('codex mcp add quire');
      await page.getByTestId('mcp-provider-antigravity').click();
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('serverUrl');
      await page.getByTestId('mcp-provider-claude').click();
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('claude mcp add');
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      await expect(page.getByTestId('settings-upload-theme-css')).toBeVisible();
      await expect(page.getByTestId('settings-download-theme-template')).toBeVisible();
    }
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
  });

  test('natural-DPI cap survives Width % lowering, low-res Title artwork warns everywhere, and pre-compile/TOC estimates match compiled counts', async ({
    page,
  }, testInfo) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'bindery-manual.epub',
      BOILERPLATE_AND_SCENE_EPUB,
      'The Bindery Manual',
    );

    // 1. Lowering Width % on a naturally capped 96x96 illustration keeps the cap on and never drops DPI.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    await expect(imgDialog).toContainText('150 DPI');
    await expect(imgDialog).toContainText(/Capped at \d+% width \(150 DPI; 200\+ DPI recommended\)/);
    const capSwitch = page.getByTestId('image-cap-natural-switch');
    await expect(capSwitch).toHaveAttribute('aria-checked', 'true');

    const widthSlider = page.getByTestId('image-slider-width').locator('input[type="range"]');
    await widthSlider.fill('50');
    await widthSlider.dispatchEvent('change');
    // Wait for debounced patch to settle; cap must stay checked and DPI must never fall below 150.
    await expect(capSwitch).toHaveAttribute('aria-checked', 'true');
    await expect(imgDialog).toContainText('150 DPI');
    await expect(imgDialog).not.toContainText(/Below 150 DPI/);

    await widthSlider.fill('10');
    await widthSlider.dispatchEvent('change');
    await expect(imgDialog).toContainText(/2\d\d DPI/, { timeout: 10_000 });
    await expect(capSwitch).toHaveAttribute('aria-checked', 'true');
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imgDialog).toBeHidden();

    // 2. Low-resolution 96x96 PNG on Title Page warns in Page Design, Status Bar, Inspector, and Reading PDF preflight.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    const pageDialog = page.getByTestId('page-design-dialog');
    await expect(pageDialog).toBeVisible();
    await page.getByTestId('page-design-file-input').setInputFiles({
      name: 'lowres-title.png',
      mimeType: 'image/png',
      buffer: buildSamplePng(96, 96),
    });
    await expect(page.getByTestId('page-design-artwork-dpi')).toHaveText('16 DPI', {
      timeout: 15_000,
    });
    await expect(page.getByTestId('page-design-artwork-dpi-note')).toBeVisible();
    await pageDialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pageDialog).toBeHidden();
    // Custom Pages opened from Book Options returns there.
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    await bookOptions.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookOptions).toBeHidden();

    await expect(page.getByTestId('status-warnings')).toBeVisible({ timeout: 10_000 });
    await page.getByTestId('status-warnings').click();
    const imgHead = page.getByTestId('inspector-tab-images');
    if ((await imgHead.getAttribute('aria-expanded')) !== 'true') {
      await imgHead.click();
    }
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toContainText('Title page');
    await expect(inspector).toContainText('16 DPI');
    await page.getByTestId('craft-inspector-close').click();

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-export-reading-pdf').click();
    const preflight = page.getByTestId('export-preflight-dialog');
    await expect(preflight).toBeVisible({ timeout: 10_000 });
    await expect(preflight).toContainText(/Title page.*16 DPI/);
    await page.keyboard.press('Escape');
    await expect(preflight).toBeHidden();

    // 3. Bundled sample book: pre-compile counts (~32 pp, no blanks), Signatures Map estimate cue,
    //    and Book Options TOC (~5, ~9, ~13) match compiled output exactly.
    await page.getByTestId('btn-close-book-home').click();
    if (testInfo.project.name === 'local-native') await page.getByTestId('confirm-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await importEpubFromWelcome(
      page,
      'canterville-ghost.epub',
      TUTORIAL_EPUB,
      'The Canterville Ghost',
    );

    const telemetry = page.getByTestId('status-telemetry');
    await expect(telemetry).toHaveAttribute('data-quire-status-pages', '32', { timeout: 15_000 });
    await expect(telemetry).toHaveAttribute('data-quire-status-blanks', '0');
    await expect(telemetry).toContainText('~32 pp');
    await expect(telemetry).not.toContainText('blank');

    await page.getByTestId('status-open-signatures-map').click();
    await expect(page.getByTestId('sig-dialog-estimated-badge')).toBeVisible();
    await expect(page.getByTestId('sig-dialog-legend')).toContainText('Text (32)');
    await expect(page.getByTestId('sig-dialog-legend')).toContainText('Blank (printer adds) (0)');
    await page.getByTestId('signatures-dialog').getByRole('button', { name: 'Close' }).click();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('switch-toc-enabled').click();
    const fidelityBadge = page.getByTestId('book-options-preview-fidelity');
    await expect(fidelityBadge).toHaveText('Not to scale');
    await expect(fidelityBadge).toHaveAttribute('data-q-tip', /estimates/i);
    await expect(page.getByTestId('book-preview-toc-heading')).toBeVisible();
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close' }).click();

    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 40_000 });
    await expect(telemetry).toHaveAttribute('data-quire-status-pages', '34');
    await expect(telemetry).toHaveAttribute('data-quire-status-blanks', '2');
    await expect(telemetry).toContainText('34 pp');
    await expect(telemetry).not.toContainText('~34 pp');

    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-preview-toc').click();
    await expect(fidelityBadge).toHaveText('Not to scale');
    await expect(fidelityBadge).not.toHaveAttribute('data-q-tip', /estimates/i);
    await expect(page.getByTestId('book-preview-toc-heading')).toBeVisible();
    await page.getByTestId('typeset-craft-dialog').getByRole('button', { name: 'Close' }).click();
  });

  test('unified warning counts, Layout & Binding handoff, and consistent 200+ DPI threshold copy', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'canterville-ghost.epub',
      TUTORIAL_EPUB,
      'The Canterville Ghost',
    );

    // Status Bar warning count matches Image DPI count when layout/binding warnings are 0.
    const statusWarnings = page.getByTestId('status-warnings');
    await expect(statusWarnings).toBeVisible({ timeout: 15_000 });
    const warnText = (await statusWarnings.textContent()) ?? '';
    const countMatch = /(\d+)\s+warning/.exec(warnText);
    expect(countMatch, `expected numeric warning count in "${warnText}"`).not.toBeNull();
    const expectedCount = Number(countMatch![1]);
    expect(expectedCount).toBeGreaterThan(0);

    await statusWarnings.click();
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();
    const imagesHead = page.getByTestId('inspector-tab-images');
    const warningsHead = page.getByTestId('inspector-tab-warnings');
    await expect(imagesHead).toHaveAttribute('aria-expanded', 'true');
    await expect(imagesHead).toContainText(`Image DPI`);
    await expect(imagesHead).toContainText(String(expectedCount));
    await expect(warningsHead).toHaveText('Layout & Binding');

    // Inspector Image DPI rows use the unified 200+ DPI threshold copy on hover/focus, never 300 DPI.
    const dpiBadge = inspector.getByText('150 DPI').first();
    await expect(dpiBadge).toBeVisible();
    await dpiBadge.hover();
    await expect(page.getByTestId('hover-tooltip')).toContainText('200+ DPI recommended', {
      timeout: 2_000,
    });
    await expect(page.getByTestId('hover-tooltip')).not.toContainText('300 DPI');
    await expect(inspector).not.toContainText('300 DPI');

    // Expanding Layout & Binding (0) shows its clear empty note right below Image DPI in the dock.
    if ((await warningsHead.getAttribute('aria-expanded')) !== 'true') {
      await warningsHead.click();
    }
    await expect(inspector).toContainText(/No layout or binding warnings\./);
    await page.getByTestId('craft-inspector-close').click();

    // Illustrations Studio uses the exact same 200+ DPI threshold copy.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    await expect(imgDialog).toContainText('150 DPI');
    const stageNotice = imgDialog.getByTestId('image-dpi-hint');
    await stageNotice.hover();
    await expect(page.getByTestId('hover-tooltip')).toContainText('200+ DPI recommended', {
      timeout: 2_000,
    });
    await expect(imgDialog).not.toContainText('300 DPI');
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imgDialog).toBeHidden();

    // Reading PDF Preflight matches the unified image DPI badge and Borderline DPI severity label.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-export-reading-pdf').click();
    const preflight = page.getByTestId('export-preflight-dialog');
    await expect(preflight).toBeVisible({ timeout: 10_000 });
    await expect(preflight).toContainText(
      expectedCount === 1 ? '1 image DPI warning' : `${expectedCount} image DPI warnings`,
    );
    await expect(preflight).toContainText('150 DPI (Borderline DPI)');
    await expect(preflight).not.toContainText('300 DPI');
    await page.keyboard.press('Escape');
    await expect(preflight).toBeHidden();
  });

  test('a theme reset keeps the file input locked across Settings visits', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Custom theme.css is a Local Native feature');
    const id = (name: string) => page.getByTestId(name);
    const open = async () => {
      await id('btn-settings').click();
      await openOptionsSection(page, 'advanced', 'settings-dialog');
    };
    await openStudio(page);
    await open();
    const picker = id('settings-theme-file-input');
    const reset = id('settings-reset-theme-css');
    await picker.setInputFiles({
      name: 'theme.css', mimeType: 'text/css', buffer: Buffer.from(':root { --q-accent: #1d4e89; }'),
    });
    await expect(reset).toBeEnabled();
    let release!: () => void;
    const pending = new Promise<void>((resolve) => { release = resolve; });
    await page.route('**/api/theme.css', async (route) => {
      if (route.request().method() !== 'DELETE') return route.continue();
      const response = await route.fetch();
      await pending;
      await route.fulfill({ response });
    });
    try {
      await reset.click();
      await expect(reset).toBeDisabled();
      await page.keyboard.press('Escape');
      await expect(id('settings-dialog')).toBeHidden();
      await open();
      await expect(picker).toBeDisabled();
      await expect(reset).toHaveAttribute('aria-busy', 'true');
      await expect(id('settings-upload-theme-css')).toBeDisabled();
      await expect(id('settings-upload-theme-css')).not.toHaveAttribute('aria-busy', 'true');
    } finally {
      release();
    }
    await expect(reset).toBeHidden();
    await expect(picker).toBeEnabled();
  });

  test('Local Native custom theme.css overrides active accent preset in both Light and Dark modes', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Custom theme.css is a Local Native feature');

    const readResolvedAccent = () =>
      page.evaluate(() => {
        const probe = document.createElement('div');
        probe.style.color = 'var(--q-accent)';
        probe.style.backgroundColor = 'var(--q-accent-fill)';
        document.body.appendChild(probe);
        const cs = getComputedStyle(probe);
        const out = { color: cs.color, fill: cs.backgroundColor };
        probe.remove();
        return out;
      });

    await openStudio(page, { width: 1280, height: 800 });
    await page.getByTestId('btn-settings').click();
    const settingsDialog = page.getByTestId('settings-dialog');
    await expect(settingsDialog).toBeVisible();

    // Activate a non-default bookcloth preset first so cascade specificity is truly tested.
    await page.getByTestId('settings-theme-control').getByRole('radio', { name: 'Light' }).click();
    await page.getByTestId('settings-accent-garnet').click();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.accent ?? null))
      .toBe('garnet');

    const customCss = [
      ':root {',
      '  --q-accent: #1d4e89;',
      '}',
      ":root[data-theme='dark'] {",
      '  --q-accent: #90caf9;',
      '  --q-accent-fill: #1565c0;',
      '}',
      '',
    ].join('\n');

    try {
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      await page.getByTestId('settings-theme-file-input').setInputFiles({
        name: 'theme.css',
        mimeType: 'text/css',
        buffer: Buffer.from(customCss, 'utf8'),
      });
      await openOptionsSection(page, 'appearance', 'settings-dialog');
      await expect(page.getByTestId('settings-accent-theme-override-hint')).toBeVisible({
        timeout: 10_000,
      });

      // Light mode: theme.css :root (0,1,0) must beat active :root:where([data-accent='garnet']) (0,1,0).
      await expect.poll(async () => (await readResolvedAccent()).color).toBe('rgb(29, 78, 137)');

      // Dark mode: theme.css :root[data-theme='dark'] (0,2,0) must beat dark preset (0,2,0).
      await page.getByTestId('settings-theme-control').getByRole('radio', { name: 'Dark' }).click();
      await expect
        .poll(async () => readResolvedAccent())
        .toEqual({ color: 'rgb(144, 202, 249)', fill: 'rgb(21, 101, 192)' });
    } finally {
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      const resetBtn = page.getByTestId('settings-reset-theme-css');
      if (await resetBtn.isVisible().catch(() => false)) {
        await resetBtn.click();
        await openOptionsSection(page, 'appearance', 'settings-dialog');
        await expect(page.getByTestId('settings-accent-theme-override-hint')).toHaveCount(0, {
          timeout: 10_000,
        });
      }
      await openOptionsSection(page, 'appearance', 'settings-dialog');
      await page.getByTestId('settings-accent-forest').click().catch(() => {});
    }
  });

  test('Craft polish invariants: Spread/Text sync & draft pill, Impose Options scroll cue/tooltip/Signatures Map handoff, and 0 ms Escape dirty guard', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'canterville-ghost.epub',
      TUTORIAL_EPUB,
      'The Canterville Ghost',
    );

    // 1. Compile the book so Spread <-> Text reading-position sync runs against real chapter pages.
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('spread-stage')).toBeVisible({ timeout: 40_000 });

    // Edit an uncommitted paragraph draft in Text view -> switch to Spread -> Status Bar surfaces clickable draft pill.
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await page.locator('[data-testid^="block-prose-"]').first().click();
    const firstBlock = page.locator('[data-testid^="block-editor-"]').first();
    const firstBlockTestId = (await firstBlock.getAttribute('data-testid'))!;
    const origText = await firstBlock.inputValue();
    const draftedText = `${origText} [draft sync check]`;
    await firstBlock.fill(draftedText);
    await expect(page.getByTestId('status-text-drafts')).toHaveCount(0);

    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('spread-stage')).toBeVisible();
    const draftPill = page.getByTestId('status-text-drafts');
    await expect(draftPill).toBeVisible();
    await expect(draftPill).toContainText('1 unsaved draft');

    // Audit contrast/occlusion with the draft pill visible in both Light and Dark themes.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      const audit = await page.evaluate(() =>
        (
          window as unknown as {
            __quireAgent: {
              auditLayout: () => {
                occludedControls: unknown[];
                contrastIssues: unknown[];
                runtimeErrors: string[];
              };
            };
          }
        ).__quireAgent.auditLayout(),
      );
      expect(audit.occludedControls, `no occluded controls in ${theme}`).toEqual([]);
      expect(audit.contrastIssues, `no contrast issues in ${theme}`).toEqual([]);
      expect(audit.runtimeErrors, `no runtime errors in ${theme}`).toEqual([]);
    }
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });

    // Turn Spread to a later chapter page, switch to Text -> syncs to that chapter without clobbering the draft.
    const nextSpreadBtn = page.getByTestId('btn-next-spread');
    for (let i = 0; i < 4; i++) {
      if (await nextSpreadBtn.isEnabled()) {
        await nextSpreadBtn.click();
      }
    }
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    // Clicking the draft pill returns directly to the drafted paragraph with the draft intact.
    if (await draftPill.isVisible()) {
      await draftPill.click();
    } else {
      await page.getByTestId('view-mode-spread').click();
      await expect(draftPill).toBeVisible();
      await draftPill.click();
    }
    await expect(page.getByTestId(firstBlockTestId)).toHaveValue(draftedText);
    // Restore original text so dirty state stays clean for the rest of the test.
    await page.getByTestId(firstBlockTestId).fill(origText);
    await expect(draftPill).toHaveCount(0);

    // 2. Impose Options: sections fit without a scroll cue, Signatures Map round-trip handoff, and 0 ms
    //    edit-to-Escape dirty guard.
    await dismissVisibleNotices(page);
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const imposeDialog = page.getByTestId('impose-options-dialog');
    await expect(imposeDialog).toBeVisible();

    // Each section fits its pane at this size, so no scroll cue shows and no control is covered.
    const scrollCue = imposeDialog.getByTestId('dialog-scroll-cue');
    for (const section of ['signatures', 'layout', 'duplex', 'creep', 'marks']) {
      await openOptionsSection(page, section, 'impose-options-dialog');
      await expect(scrollCue, section).toHaveCount(0);
      const imposeAudit = await page.evaluate(() =>
        (
          window as unknown as {
            __quireAgent: {
              auditLayout: () => { occludedControls: unknown[]; runtimeErrors: string[] };
            };
          }
        ).__quireAgent.auditLayout(),
      );
      expect(imposeAudit.occludedControls, section).toEqual([]);
      expect(imposeAudit.runtimeErrors, section).toEqual([]);
    }
    await openOptionsSection(page, 'signatures', 'impose-options-dialog');

    // Gathering-mode summary banner + round-trip Open Signatures Map handoff.
    const gatheringBanner = page.getByTestId('impose-gathering-banner');
    await expect(gatheringBanner).toContainText('Gatherings: Balanced');
    await page.getByTestId('impose-options-open-signatures-map').click();
    const sigDialog = page.getByTestId('signatures-dialog');
    await expect(sigDialog).toBeVisible();
    await expect(imposeDialog).toBeHidden();
    await page.getByTestId('sig-dialog-uniform-sigs').click();
    await sigDialog.getByRole('button', { name: 'Close' }).click();
    await expect(sigDialog).toBeHidden();
    await expect(imposeDialog).toBeVisible();
    await expect(gatheringBanner).toContainText('Gatherings: Uniform');

    // 0 ms edit-to-Escape dirty guard in Impose Options: a refused Custom signatures draft asks.
    const customSigsInput = page.getByTestId('input-custom-signatures');
    await customSigsInput.focus();
    await customSigsInput.evaluate((node) => {
      const input = node as HTMLInputElement;
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      setter.call(input, '4, 4, x');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
      );
    });
    await expect(imposeDialog).toBeVisible();
    await expect(page.getByTestId('dialog-dirty-discard')).toBeVisible();
    await page.getByTestId('dialog-dirty-discard').click();
    await expect(imposeDialog).toBeHidden();

    // 3. IllustrationsDialog flushes caption cleanly on Escape (commit-on-blur, no dirty guard).
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    const captionInput = page.getByTestId('image-caption-input');
    await captionInput.fill('Committed on Escape caption');
    await page.keyboard.press('Escape');
    await expect(imgDialog).toBeHidden();
    await page.getByTestId('ribbon-open-images').click();
    await expect(captionInput).toHaveValue('Committed on Escape caption');
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imgDialog).toBeHidden();
  });

  test('phone spacing labels center in narrow bands and clear compressed bands', async ({
    page,
  }) => {
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'spacing.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await page.keyboard.press('Control+k');
    await page.getByTestId('palette-item-chapter-start').click();
    await page.getByTestId('select-chapter-start').click();
    await page.getByRole('option', { name: /Same page/i }).click();
    await page.evaluate(() => document.fonts.ready);

    for (const [field, part, value] of [
      ['top', 'chapterSink', '120'],
      ['top', 'chapterSink', '119.5'],
      ['break', 'inlineGap', '99.5'],
    ]) {
      const input = page.getByTestId(`input-chapter-${field}-space`);
      await input.fill(value);
      await input.press('Enter');
      const band = page.getByTestId('book-options-preview').locator(`[data-link="${part}"]`);
      await band.click();
      await expect(input).toBeFocused();
      const label = band.locator('[data-dim] b');
      await expect(label).toHaveText(`${value} mm`);
      await expect(label).toBeVisible();
      const box = (await band.boundingBox())!;
      const text = (await label.boundingBox())!;
      expect(text.x).toBeGreaterThan(box.x);
      expect(text.x + text.width).toBeLessThan(box.x + box.width);
      expect(Math.abs(text.x + text.width / 2 - (box.x + box.width / 2))).toBeLessThan(1);
    }

    // A tightly packed title can leave less vertical room than the label needs.
    await page.getByTestId('select-chapter-label-mode').click();
    await page.getByRole('option').nth(2).click();
    const titleSize = page.getByTestId('input-chapter-title-size');
    await titleSize.fill('30');
    await titleSize.press('Enter');
    const stage = page.getByTestId('book-options-preview');
    const after = stage.locator('[data-link="chapterAfter"]');
    await after.click();
    const label = after.locator('[data-dim] b');
    await expect(label).toBeVisible();
    const band = (await after.boundingBox())!;
    const text = (await label.boundingBox())!;
    expect(band.height).toBeLessThan(text.height);
    expect(text.x).toBeGreaterThan((await stage.boundingBox())!.x);
    expect(text.x + text.width).toBeLessThan(band.x);
  });

  test('a select field\'s help adds the selected option\'s note, by focus and hover, and stays quiet while the list is open', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 800 });
    await importEpubFromWelcome(page, 'canterville-ghost.epub', TUTORIAL_EPUB, 'The Canterville Ghost');
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await openOptionsSection(page, 'heads');
    const field = page.getByTestId('select-page-number-position');
    const help = page.locator('[data-q-slot="select"]', { has: field });
    const tip = page.getByTestId('hover-tooltip');
    const fieldHelp = 'Where page numbers sit.';
    const note = 'A page that opens a chapter carries its number at the bottom center.';
    const description = () => field.evaluate((el) => {
      const id = el.getAttribute('aria-describedby');
      return id ? document.getElementById(id)?.textContent ?? null : null;
    });

    await expect(field).toHaveText('Bottom center');
    await expect(help).toHaveAttribute('data-q-tip', fieldHelp);
    expect(await description()).toBeNull();
    // Keyboard focus shows the help; opening the list silences it.
    await field.focus();
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Tab');
    await expect(field).toBeFocused();
    await expect(tip).toHaveText(fieldHelp);
    await page.keyboard.press('ArrowDown');
    await expect(page.getByRole('option', { name: 'Top outer', exact: true })).toBeVisible();
    await expect(tip).toHaveCount(0);
    await page.getByRole('option', { name: 'Top outer', exact: true }).click();
    await expect(field).toHaveText('Top outer');
    await expect(help).toHaveAttribute('data-q-tip', `${fieldHelp} ${note}`);
    expect(await description()).toBe(note);
    await page.mouse.move(0, 0);
    await field.hover();
    await expect(tip).toHaveText(`${fieldHelp} ${note}`);
    // A long press on a touch screen reads the same help.
    await page.mouse.move(0, 0);
    await expect(tip).toHaveCount(0);
    await field.evaluate((el) => {
      const { x, y, width, height } = el.getBoundingClientRect();
      el.dispatchEvent(new PointerEvent('pointerdown', {
        pointerType: 'touch', pointerId: 7, isPrimary: true, bubbles: true,
        clientX: x + width / 2, clientY: y + height / 2,
      }));
    });
    await expect(tip).toHaveText(`${fieldHelp} ${note}`);
    await field.evaluate((el) => el.dispatchEvent(new PointerEvent('pointercancel', {
      pointerType: 'touch', pointerId: 7, isPrimary: true, bubbles: true,
    })));
    // Another option drops the note again.
    await field.click();
    await expect(tip).toHaveCount(0);
    await page.getByRole('option', { name: 'Bottom outer', exact: true }).click();
    await expect(help).toHaveAttribute('data-q-tip', fieldHelp);
    expect(await description()).toBeNull();
  });

  test('Book Options & Images preview links and Ctrl+wheel on select and number fields', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Book Options bidirectional preview links + Ctrl+wheel on QSelect and QNumberInput.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookDialog = page.getByTestId('typeset-craft-dialog');
    await expect(bookDialog).toBeVisible();

    const headingSelect = page.getByTestId('select-heading-style');
    const previewStage = page.locator('[data-testid="book-options-preview"] [data-active-link]');
    await headingSelect.hover();
    await expect(previewStage).toHaveAttribute('data-active-link', 'chapterHeading');

    // Click a figure part in the preview to switch section & focus its controlling field (Chapter tab + Pages tab).
    await page
      .locator('[data-testid="book-options-preview"] [data-link="pageNumbers"]')
      .first()
      .click();
    await expect(page.getByTestId('select-page-number-position')).toBeFocused();

    await openOptionsSection(page, 'pages');
    await page.getByTestId('switch-toc-enabled').click();
    await page.getByTestId('book-preview-toc').click();
    await page
      .locator('[data-testid="book-options-preview"] [data-link="tocTitle"]')
      .first()
      .click();
    await expect(page.getByTestId('input-toc-title')).toBeFocused();
    await openOptionsSection(page, 'opener');
    await page.getByTestId('book-preview-chapter').click();

    const dispatchWheel = (
      locator: ReturnType<typeof page.getByTestId>,
      init: { deltaY: number; ctrlKey: boolean },
    ) =>
      locator.evaluate((el, opts) => {
        const ev = new WheelEvent('wheel', {
          deltaY: opts.deltaY,
          ctrlKey: opts.ctrlKey,
          bubbles: true,
          cancelable: true,
        });
        el.dispatchEvent(ev);
        return ev.defaultPrevented;
      }, init);

    // Plain wheel on QSelect must not change value or preventDefault; Ctrl+wheel prevents zoom and steps without wrapping.
    const initialHeading = (await headingSelect.textContent()) ?? '';
    expect(await dispatchWheel(headingSelect, { deltaY: 120, ctrlKey: false })).toBe(false);
    await expect(headingSelect).toHaveText(initialHeading);

    expect(await dispatchWheel(headingSelect, { deltaY: 120, ctrlKey: true })).toBe(true);
    await expect(headingSelect).toContainText(/Left/i);
    expect(await dispatchWheel(headingSelect, { deltaY: 120, ctrlKey: true })).toBe(true);
    await expect(headingSelect).toContainText(/Ornamental/i);
    // Past last option: no wrap-around, still suppresses browser zoom on the field.
    expect(await dispatchWheel(headingSelect, { deltaY: 120, ctrlKey: true })).toBe(true);
    await expect(headingSelect).toContainText(/Ornamental/i);
    // Step back up.
    expect(await dispatchWheel(headingSelect, { deltaY: -120, ctrlKey: true })).toBe(true);
    await expect(headingSelect).toContainText(/Left/i);

    // A plain wheel scrolls past or over a QNumberInput, and steps it only once the mouse has
    // travelled onto it and rested; Ctrl+wheel steps by 1 step at once and clamps.
    const topSpace = page.getByTestId('input-chapter-top-space');
    const armedTopSpace = page.locator('[data-wheel-armed]', { has: topSpace });
    await expect(topSpace).toHaveValue('14');
    expect(await dispatchWheel(topSpace, { deltaY: -120, ctrlKey: false })).toBe(false);
    await expect(topSpace).toHaveValue('14');
    // The mouse travels onto the field and the wheel rolls on at once, as when a sheet bottoms out
    // under the pointer (a dispatched wheel scrolls nothing): every notch stays a scroll.
    const notchesTaken = await topSpace.evaluate((el) => {
      const box = el.getBoundingClientRect();
      const clientY = box.top + box.height / 2;
      for (const clientX of [box.left + 4, box.left + 12]) {
        el.dispatchEvent(
          new PointerEvent('pointermove', { pointerType: 'mouse', clientX, clientY, bubbles: true }),
        );
      }
      let taken = 0;
      for (let i = 0; i < 4; i += 1) {
        const ev = new WheelEvent('wheel', { deltaY: 120, bubbles: true, cancelable: true });
        el.dispatchEvent(ev);
        if (ev.defaultPrevented) taken += 1;
      }
      return taken;
    });
    expect(notchesTaken).toBe(0);
    await expect(topSpace).toHaveValue('14');
    await expect(armedTopSpace).toHaveCount(0);
    // The mouse travels onto the field and rests: it takes the wheel.
    const topSpaceBox = (await topSpace.boundingBox())!;
    const onField = {
      x: topSpaceBox.x + topSpaceBox.width / 2,
      y: topSpaceBox.y + topSpaceBox.height / 2,
    };
    await page.mouse.move(topSpaceBox.x + 2, onField.y);
    await page.mouse.move(onField.x, onField.y, { steps: 3 });
    await expect(armedTopSpace).toHaveCount(1);
    expect(await dispatchWheel(topSpace, { deltaY: -120, ctrlKey: false })).toBe(true);
    await expect(topSpace).toHaveValue('16');
    expect(await dispatchWheel(topSpace, { deltaY: 120, ctrlKey: false })).toBe(true);
    await expect(topSpace).toHaveValue('14');
    // A scroll that does not hold the field (the preview pane) leaves it armed.
    await page
      .getByTestId('book-options-preview')
      .evaluate((el) => el.dispatchEvent(new Event('scroll')));
    await expect(armedTopSpace).toHaveCount(1);
    expect(await dispatchWheel(topSpace, { deltaY: -120, ctrlKey: false })).toBe(true);
    await expect(topSpace).toHaveValue('16');
    expect(await dispatchWheel(topSpace, { deltaY: 120, ctrlKey: false })).toBe(true);
    await expect(topSpace).toHaveValue('14');
    // A scroll of the sheet that holds the field ends the rest until the mouse travels again.
    await bookDialog
      .locator('[data-q-slot="options-scroll"]')
      .evaluate((el) => el.dispatchEvent(new Event('scroll')));
    await expect(armedTopSpace).toHaveCount(0);
    expect(await dispatchWheel(topSpace, { deltaY: -120, ctrlKey: false })).toBe(false);
    await expect(topSpace).toHaveValue('14');
    await page.mouse.move(onField.x + 6, onField.y, { steps: 3 });
    await expect(armedTopSpace).toHaveCount(1);
    await page.mouse.move(0, 0);
    await expect(armedTopSpace).toHaveCount(0);
    expect(await dispatchWheel(topSpace, { deltaY: -120, ctrlKey: false })).toBe(false);
    await expect(topSpace).toHaveValue('14');

    expect(await dispatchWheel(topSpace, { deltaY: -96, ctrlKey: true })).toBe(true);
    await expect(topSpace).toHaveValue('16');
    expect(await dispatchWheel(topSpace, { deltaY: 96, ctrlKey: true })).toBe(true);
    await expect(topSpace).toHaveValue('14');

    // Clamp at min (0) without wrap-around; browser zoom still suppressed on the field.
    await topSpace.fill('0');
    await topSpace.press('Enter');
    await expect(topSpace).toHaveValue('0');
    expect(await dispatchWheel(topSpace, { deltaY: 120, ctrlKey: true })).toBe(true);
    await expect(topSpace).toHaveValue('0');

    // A chapter can open a fresh page or follow text in the same book.
    await page.getByTestId('select-chapter-start').click();
    await page.getByRole('option', { name: /Same page/i }).click();
    const gap = page.getByTestId('input-chapter-break-space');
    await expect(topSpace).toHaveValue('0');
    await expect(gap).toBeEnabled();
    await topSpace.fill('23');
    await topSpace.press('Enter');
    for (const [field, link] of [[gap, 'inlineGap'], [topSpace, 'chapterSink']] as const) {
      await field.hover();
      await expect(previewStage).toHaveAttribute('data-active-link', link);
      const part = previewStage.locator(`[data-link="${link}"]`);
      await expect(part).toHaveAttribute('data-linked', '');
      await part.click();
      await expect(field).toBeFocused();
    }

    await bookDialog.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookDialog).toBeHidden();

    // 2. Disabled select (Source rotation is PDF-only on EPUB) ignores Ctrl+wheel without calling preventDefault.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const imposeDialog = page.getByTestId('impose-options-dialog');
    await expect(imposeDialog).toBeVisible();
    await openOptionsSection(page, 'layout', 'impose-options-dialog');
    const sourceRot = page.getByTestId('select-source-rotation');
    await expect(sourceRot).toBeDisabled();
    const beforeDisabled = (await sourceRot.textContent()) ?? '';
    expect(await dispatchWheel(sourceRot, { deltaY: 120, ctrlKey: true })).toBe(false);
    await expect(sourceRot).toHaveText(beforeDisabled);

    // Read-only QNumberInput (`input-creep-mm` in Auto creep mode) also ignores Ctrl+wheel.
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await page.getByTestId('creep-mode-control').getByRole('radio', { name: /Auto/i }).click();
    const creepInput = page.getByTestId('input-creep-mm');
    await expect(creepInput).toHaveAttribute('readonly', '');
    // Auto fills in the creep the core computes for this book; read the field once it has.
    await expect(creepInput).not.toHaveValue('0');
    const beforeReadOnly = await creepInput.inputValue();
    expect(await dispatchWheel(creepInput, { deltaY: -120, ctrlKey: true })).toBe(false);
    await expect(creepInput).toHaveValue(beforeReadOnly);
    await imposeDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imposeDialog).toBeHidden();

    // 3. ImagesDialog preview-to-setting link: clicking caption focuses caption input on both inline and bleed plate.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog).toBeVisible();
    const captionInput = page.getByTestId('image-caption-input');
    await captionInput.fill('Linked caption preview');
    await captionInput.press('Enter');
    const previewCaption = page.getByTestId('image-preview-caption');
    await expect(previewCaption).toBeVisible();
    await previewCaption.click();
    await expect(captionInput).toBeFocused();

    // Switch to full-page plate + Fill (bleed) and confirm the bleed caption link stays clickable.
    await page.getByTestId('image-placement-control').getByRole('radio', { name: /Plate/i }).click();
    await page.getByTestId('image-plate-fit-control').getByRole('radio', { name: /Cover|Fill/i }).click();
    await expect(page.getByTestId('image-page-preview')).toHaveAttribute('data-plate-fit', 'cover');
    await page.getByTestId('image-preview-caption').click();
    await expect(captionInput).toBeFocused();
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imgDialog).toBeHidden();
  });
  test('tips clear footers, dismiss buttons and nearby previews even in short dialogs', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
    await openStudio(page, { width: 390, height: 780 });
    await importEpubFromWelcome(page, 'canterville-ghost.epub', TUTORIAL_EPUB);
    const id = (name: string) => page.getByTestId(name);
    await expect(id('preview-svg-page-1')).toBeVisible();

    const expectClear = (name: string) =>
      expectClearTip(page, id(name), '[data-q-dialog-footer], [data-q-dialog-dismiss], [data-agent-watch]');

    await id('ribbon-tab-edit').click();
    await id('ribbon-book-pages').click();
    await expectClear('book-pages-show-in-spread');
    await id('book-pages-close').click();
    await expect(id('hover-tooltip')).toBeHidden();

    await id('ribbon-tab-edit').click();
    await id('ribbon-open-images').click();
    await expectClear('image-toggle-original');
    await expectClear('image-width-note');
    await page.keyboard.press('Escape');
    await expect(id('images-dialog')).toBeHidden();
    await expect(id('hover-tooltip')).toBeHidden();

    await page.setViewportSize({ width: 390, height: 300 });
    await id('ribbon-tab-typeset').click();
    await id('btn-more-typeset-options').click();
    await expectClear('book-options-preview-fidelity');
  });

  test('page and status hints keep each other and an open notice readable', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'canterville-ghost.epub', TUTORIAL_EPUB);
    const notice = page.getByTestId('toast-stack').locator('[data-q-persistent-overlay]').first();
    // Hold the import notice open until both directions have been exercised.
    await notice.focus();
    const bars = '[data-q-toast-float], [data-testid="status-bar"], [data-q-persistent-overlay]';
    for (const withNotice of [true, false]) {
      await expectClearTip(page, page.getByTestId('spread-indicator'), bars);
      await expectClearTip(page, page.getByTestId('status-telemetry').locator('[data-seg="pages"]'), bars);
      if (withNotice) {
        await expect(notice).toBeFocused();
        await dismissVisibleNotices(page);
      }
    }
  });

  test('hover tips show beside lists that sit in the layout and stay off while a menu floats open', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await startTutorialFromWelcome(page);
    const tip = page.getByTestId('hover-tooltip');

    // The open step list sits in the guide, so the guide's other controls keep their tips.
    await page.getByTestId('tutorial-step-button').click();
    await expect(page.getByTestId('tutorial-step-list')).toBeVisible();
    await page.getByTestId('tutorial-close').hover();
    await expect(tip).toBeVisible({ timeout: 2_000 });
    // The step button names the list it opened, so its own tip stays off that list.
    await expectNoTipWhile(page, () => page.getByTestId('tutorial-step-button').hover());
    await page.keyboard.press('Escape');
    await closeTutorialGuide(page);

    // Beside the Illustrations subject list, the DPI badge shows its advice above itself.
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const imgDialog = page.getByTestId('images-dialog');
    await expect(imgDialog.getByTestId('images-rail-list')).toBeVisible();
    const badge = imgDialog.getByTestId('image-dpi-badge');
    await badge.hover();
    await expect(tip).toContainText('200+ DPI recommended', { timeout: 2_000 });
    const tipBox = (await tip.boundingBox())!;
    const badgeBox = (await badge.boundingBox())!;
    expect(tipBox.y + tipBox.height).toBeLessThanOrEqual(badgeBox.y);
    await imgDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imgDialog).toBeHidden();

    // While a select's list floats open, neither its trigger nor another control shows a tip.
    await page.getByTestId('ribbon-tab-typeset').click();
    const trim = page.getByTestId('select-trim-preset');
    await trim.hover();
    await expect(tip).toBeVisible({ timeout: 2_000 });
    await trim.click();
    await expect(page.locator('[data-q-slot="select-content"]')).toBeVisible();
    const other = (await page.getByTestId('btn-more-typeset-options').boundingBox())!;
    await expectNoTipWhile(page, () =>
      page.mouse.move(other.x + other.width / 2, other.y + other.height / 2, { steps: 5 }),
    );
    const trimBox = (await trim.boundingBox())!;
    await expectNoTipWhile(page, () =>
      page.mouse.move(trimBox.x + trimBox.width - 4, trimBox.y + trimBox.height / 2, { steps: 5 }),
    );
    await page.keyboard.press('Escape');
  });
});
