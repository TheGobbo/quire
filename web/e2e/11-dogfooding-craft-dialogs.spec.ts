import { expect, test } from '@playwright/test';
import { buildSampleEpub, buildSamplePdf, loadGrandChronicleEpub } from './fixtures';
import { importEpubFromWelcome, importPdfFromWelcome, openStudio } from './helpers';

const GRAND_CHRONICLE = loadGrandChronicleEpub();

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

test.describe('Dogfooding Craft Pass — Dialogs, Previews, Custom Pages & Perf Coalescing', () => {
  test('boilerplate pill hides once excluded, excluded banner dismisses while staying in Craft Inspector, and rapid Hyphenate clicks stay responsive', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'bindery-manual.epub',
      BOILERPLATE_AND_SCENE_EPUB,
      'The Bindery Manual',
    );

    // 1. Structure > Exclude boilerplate pill is hidden on import because auto-detected boilerplate
    //    (Table of Contents + Project Gutenberg License) is already excluded!
    await page.getByTestId('ribbon-tab-structure').click();
    const excludePill = page.getByTestId('ribbon-exclude-boilerplate');
    await expect(excludePill).toHaveCount(0);

    // 2. Selecting an excluded boilerplate chapter shows dismissible yellow banner (×) AND lists it in Craft Inspector
    const excludedNode = page
      .locator('[data-testid^="tree-node-"]')
      .filter({ hasText: /Table of Contents/i })
      .first();
    await excludedNode.click();
    const banner = page.getByTestId('excluded-chapter-banner');
    await expect(banner).toBeVisible({ timeout: 15_000 });

    // Re-include it -> Exclude boilerplate pill appears! Click Exclude -> pill vanishes again!
    await page.getByTestId('btn-reinclude-chapter').click();
    await expect(excludePill).toBeVisible({ timeout: 15_000 });
    await excludePill.click();
    await expect(excludePill).toHaveCount(0, { timeout: 15_000 });

    // Re-select the excluded chapter, dismiss the yellow banner with ×, and confirm it remains in Craft Inspector
    await excludedNode.click();
    await expect(banner).toBeVisible({ timeout: 15_000 });
    await page.getByTestId('btn-dismiss-excluded-banner').click();
    await expect(banner).toHaveCount(0);

    // Craft Inspector → Warnings still lists the excluded chapter warning after dismissal
    await page.getByTestId('status-inspector-toggle').click();
    await page.getByTestId('inspector-tab-warnings').click();
    await expect(page.getByTestId('craft-inspector')).toContainText(/excluded from printed volumes/i);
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

  test('Auto-Split literary Book groups preview half-title dividers directly, customize pages via external artwork, and Book Options shows live headers, ornament image, aligned Drop Cap & smart TOC', async ({
    page,
  }) => {
    await openStudio(page, { width: 1280, height: 800 });
    await importEpubFromWelcome(
      page,
      'grand-chronicle.epub',
      GRAND_CHRONICLE,
      'The Grand Bindery Chronicle',
    );

    // 1. Auto-Split 300-page chronicle into multiple volumes (~120 pp each) with Literary Book groups enabled
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeVisible();
    await page.getByTestId('auto-split-target-pages').fill('120');
    await page.getByTestId('auto-split-group-books').click();
    await page.getByTestId('confirm-auto-split').click();
    await expect(page.getByTestId('auto-split-dialog')).toBeHidden({ timeout: 20_000 });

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
    await expect(page.getByTestId('page-design-artwork-preview')).toBeVisible({ timeout: 15_000 });
    await pageDialog.getByRole('button', { name: 'Done' }).click();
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

    // Enable Drop Cap -> Lines & Gap share the exact same top Y alignment as the Drop Cap field
    await page.getByTestId('select-drop-cap').click();
    await page.getByRole('option', { name: /Typographic/i }).click();
    const linesBox = await page.getByTestId('input-drop-cap-lines').boundingBox();
    const gapBox = await page.getByTestId('input-drop-cap-gap').boundingBox();
    expect(linesBox && gapBox).toBeTruthy();
    expect(Math.abs(linesBox!.y - gapBox!.y)).toBeLessThanOrEqual(2);

    // Select custom ornament -> renders real <image> in preview & reveals Ornament height control
    await page.getByTestId('select-scene-break-ornament').click();
    await page.getByRole('option', { name: 'hat-fleuron' }).click();
    await expect(page.getByTestId('input-scene-break-height')).toBeVisible();
    await expect(page.getByTestId('book-preview-ornament-img')).toBeVisible({ timeout: 10_000 });

    // Toggling Running headers switches to Body Spread and visibly toggles headers on the SVG spread
    await expect(page.getByTestId('book-preview-running-header-left')).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('book-preview-running-header-left')).toHaveCount(0);
    await page.getByTestId('switch-headers').click();
    await expect(page.getByTestId('book-preview-running-header-left')).toBeVisible();

    // Enabling TOC on a grouped book automatically selects Level 2 (Books & Chapters)
    await page.getByTestId('switch-toc-enabled').click();
    await expect(page.getByTestId('select-toc-depth')).toContainText(/2 — Books & Chapters/i);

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
    await page.getByTestId('page-design-dialog').getByRole('button', { name: 'Done' }).click();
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

    await page.getByTestId('impose-preview-back').click();
    await page.getByTestId('impose-preview-folding').click();
    await expect(page.getByTestId('impose-options-preview')).toContainText(/Signatures/i);
    await page.getByTestId('impose-preview-front').click();

    await page.getByTestId('select-sig-preset').click();
    const bookletOpt = page.getByRole('option', { name: /Single Booklet/i });
    await expect(bookletOpt).toHaveAttribute('aria-disabled', 'true');
    await page.keyboard.press('Escape');
    await impDialog.getByRole('button', { name: 'Close' }).click();

    // 2. Signatures Map Dialog: toggling Uniform signatures ON turns 75 sheets (19 sigs ending in 3 sheets)
    //    into uniform 4-sheet signatures (19 × 4 = 76 sheets) WITHOUT flashing BusyOverlay while open!
    await page.getByTestId('btn-open-signatures-dialog').click();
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
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('codex mcp add quire');
      await page.getByTestId('mcp-provider-antigravity').click();
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('serverUrl');
      await page.getByTestId('mcp-provider-claude').click();
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText('claude mcp add');
      await expect(page.getByTestId('settings-upload-theme-css')).toBeVisible();
      await expect(page.getByTestId('settings-download-theme-template')).toBeVisible();
    }
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Close' }).click();
  });
});
