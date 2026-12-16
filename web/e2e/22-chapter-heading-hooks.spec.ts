import { expect, type Page, test } from './test';
import { buildSampleEpub, buildSamplePng } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, openStudio } from './helpers';

const HEADING_HOOKS_EPUB = buildSampleEpub({
  title: 'Heading Hooks Studio',
  chapters: 3,
  paragraphsPerChapter: 5,
});

const FLOURISH_SVG = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 30"><path d="M8 15 Q35 2 60 15 T112 15" fill="none" stroke="#3a2c24" stroke-width="3" stroke-linecap="round"/><circle cx="60" cy="15" r="4" fill="#8b3a2b"/></svg>',
  'utf8',
);
const LOWRES_ORNAMENT_PNG = buildSamplePng(40, 12);

interface AuditReport {
  viewport: { width: number; height: number };
  theme: string;
  locale: string;
  clippedControls: unknown[];
  horizontalOverflows: Array<{ testId?: string }>;
  belowFoldControls: Array<{ containerScrollable?: boolean }>;
  overlappingControls: unknown[];
  overlayOverlaps: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  runtimeErrors: string[];
}

const auditLayout = (page: Page): Promise<AuditReport> =>
  page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );

async function expectDialogAuditClean(page: Page, width: number) {
  await dismissVisibleNotices(page);
  const audit = await auditLayout(page);
  const unexpectedOverflows =
    width < 600
      ? audit.horizontalOverflows.filter(
          (o) => !(o.testId ?? '').startsWith('ribbon-panel-') && o.testId !== 'book-options-preview',
        )
      : audit.horizontalOverflows;
  expect(audit.clippedControls, 'clipped controls').toEqual([]);
  expect(unexpectedOverflows, 'horizontal overflows').toEqual([]);
  expect(
    audit.belowFoldControls.filter((c) => !c.containerScrollable),
    'unreachable below-fold controls',
  ).toEqual([]);
  expect(audit.overlappingControls, 'overlapping controls').toEqual([]);
  expect(audit.overlayOverlaps, 'overlay overlaps').toEqual([]);
  expect(audit.occludedControls, 'occluded controls').toEqual([]);
  expect(audit.contrastIssues, 'contrast issues').toEqual([]);
  expect(audit.runtimeErrors, 'runtime errors').toEqual([]);
}

async function cleanupUploadedOrnaments(
  page: Page,
  ids: readonly string[],
  width: number,
): Promise<void> {
  if (ids.length === 0 || page.isClosed()) return;
  const assetsDialog = page.getByTestId('assets-dialog');
  if (!(await assetsDialog.isVisible().catch(() => false))) {
    for (let i = 0; i < 4; i++) {
      const openModal = page.locator('[role="dialog"], [role="alertdialog"]').first();
      if (!(await openModal.isVisible().catch(() => false))) break;
      await page.keyboard.press('Escape');
      await openModal.waitFor({ state: 'hidden', timeout: 3_000 }).catch(() => {});
    }
    await page.getByTestId('ribbon-tab-file').click();
    if (width < 600) {
      await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    }
    await page.getByTestId('ribbon-manage-assets').click();
    await expect(assetsDialog).toBeVisible();
  }
  for (const id of ids) {
    const removeBtn = assetsDialog.getByTestId(`remove-ornament-${id}`);
    if (!(await removeBtn.isVisible().catch(() => false))) continue;
    await removeBtn.click();
    const confirmBtn = page.getByTestId('confirm-remove-inuse-asset');
    const needsConfirm = await Promise.race([
      confirmBtn
        .waitFor({ state: 'visible', timeout: 5_000 })
        .then(() => true)
        .catch(() => false),
      removeBtn
        .waitFor({ state: 'hidden', timeout: 5_000 })
        .then(() => false)
        .catch(() => false),
    ]);
    if (needsConfirm && (await confirmBtn.isVisible().catch(() => false))) {
      await confirmBtn.click();
      await expect(page.getByTestId('assets-remove-inuse-confirm')).toBeHidden({ timeout: 10_000 });
    }
    await expect(removeBtn).toBeHidden({ timeout: 10_000 });
  }
  await assetsDialog.locator('[data-q-dialog-dismiss]').click();
  await expect(assetsDialog).toBeHidden();
}

test.describe('Book-Wide Chapter Heading Craft Hooks', () => {
  test('ornament upload, live preview alignment/position/height, DPI badge, Inspector jump, compile spread, and Reset Defaults', async ({
    page,
  }, testInfo) => {
    const studio = await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'heading-hooks.epub', HEADING_HOOKS_EPUB, 'Heading Hooks Studio');

    const uploadedOrnaments: string[] = [];
    try {
      await page.getByTestId('ribbon-tab-typeset').click();
      await page.getByTestId('btn-more-typeset-options').click();
      const bookDialog = page.getByTestId('typeset-craft-dialog');
      await expect(bookDialog).toBeVisible();

      // 1. Resting state: honest inline cues, plus empty-library Add in Assets shortcut when fresh.
      await expect(page.getByTestId('select-heading-font')).toContainText(/Match body font/i);
      await expect(page.getByTestId('book-opt-reason-heading-font')).toHaveText(/Not in preview/i);
      await expectDialogAuditClean(page, 1366);

      const addShortcut = page.getByTestId('book-options-add-heading-ornament');
      if (testInfo.project.name === 'browser-wasm') {
        // Browser WASM IndexedDB always starts empty, so the empty-state shortcut must render.
        await expect(addShortcut).toBeVisible();
      }
      const assetsDialog = page.getByTestId('assets-dialog');
      const startedEmpty = await addShortcut.isVisible();
      if (startedEmpty) {
        await expect(page.getByTestId('select-heading-ornament')).toBeDisabled();
        // Clicking "Add in Assets" opens Assets dialog and returns to Book Options on close.
        await addShortcut.click();
        await expect(bookDialog).toBeHidden();
        await expect(assetsDialog).toBeVisible();
      } else {
        // On local-native, earlier specs (e.g. spec 11) may leave pre-existing library ornaments.
        await expect(page.getByTestId('select-heading-ornament')).toBeEnabled();
        await bookDialog.getByRole('button', { name: 'Close Book Options' }).click();
        await expect(bookDialog).toBeHidden();
        await page.getByTestId('ribbon-tab-file').click();
        await page.getByTestId('ribbon-manage-assets').click();
        await expect(assetsDialog).toBeVisible();
      }

      await page.getByTestId('assets-ornament-file').setInputFiles({
        name: 'flourish-vec.svg',
        mimeType: 'image/svg+xml',
        buffer: FLOURISH_SVG,
      });
      uploadedOrnaments.push('flourish-vec');
      await expect(page.getByTestId('asset-thumb-ornaments-flourish-vec')).toBeVisible({
        timeout: 15_000,
      });

      await page.getByTestId('assets-ornament-file').setInputFiles({
        name: 'tiny-orn.png',
        mimeType: 'image/png',
        buffer: LOWRES_ORNAMENT_PNG,
      });
      uploadedOrnaments.push('tiny-orn');
      await expect(page.getByTestId('asset-thumb-ornaments-tiny-orn')).toBeVisible({
        timeout: 15_000,
      });

      await assetsDialog.getByRole('button', { name: 'Close' }).click();
      await expect(assetsDialog).toBeHidden();
      if (startedEmpty) {
        await expect(bookDialog).toBeVisible();
      } else {
        await page.getByTestId('ribbon-tab-typeset').click();
        await page.getByTestId('btn-more-typeset-options').click();
        await expect(bookDialog).toBeVisible();
      }

      // 2. Select vector ornament -> appears below heading in live preview and enables position/height.
      await expect(page.getByTestId('select-heading-ornament')).toBeEnabled();
      await expect(page.getByTestId('heading-ornament-position-above')).toBeDisabled();
      await expect(page.getByTestId('input-heading-ornament-height')).toBeDisabled();

      await page.getByTestId('select-heading-ornament').click();
      await page.getByRole('option', { name: 'flourish-vec' }).click();

      await expect(page.getByTestId('heading-ornament-position-above')).toBeEnabled();
      await expect(page.getByTestId('input-heading-ornament-height')).toBeEnabled();
      const ornGroup = page.getByTestId('book-preview-heading-ornament');
      const ornImg = page.getByTestId('book-preview-heading-ornament-img');
      const headingRect = page.getByTestId('book-preview-chapter-heading');
      await expect(ornImg).toBeVisible({ timeout: 10_000 });
      await expect(ornGroup).toHaveAttribute('data-position', 'below');
      await expect(ornGroup).toHaveAttribute('data-align', 'center');
      expect(await ornImg.evaluate((el) => getComputedStyle(el).objectPosition)).toBe('50% 50%');

      const belowOrnBox = await ornImg.boundingBox();
      const belowHeadBox = await headingRect.boundingBox();
      expect(belowOrnBox && belowHeadBox).toBeTruthy();
      expect(belowOrnBox!.y).toBeGreaterThan(belowHeadBox!.y + belowHeadBox!.height - 1);

      // 3. Switch to Left + Above -> ornament moves above title and aligns flush start!
      await page.getByTestId('select-heading-style').click();
      await page.getByRole('option', { name: /Left/i }).click();
      await page.getByTestId('heading-ornament-position-above').click();
      await expect(ornGroup).toHaveAttribute('data-position', 'above');
      await expect(ornGroup).toHaveAttribute('data-align', 'start');
      expect(await ornImg.evaluate((el) => getComputedStyle(el).objectPosition)).toBe('0% 50%');

      const aboveOrnBox = await ornImg.boundingBox();
      const aboveHeadBox = await headingRect.boundingBox();
      expect(aboveOrnBox && aboveHeadBox).toBeTruthy();
      expect(aboveOrnBox!.y + aboveOrnBox!.height).toBeLessThanOrEqual(aboveHeadBox!.y + 2);
      expect(Math.abs(aboveOrnBox!.x - aboveHeadBox!.x)).toBeLessThanOrEqual(2);
      // Ornament width fits its aspect ratio instead of spanning the whole text block.
      const spreadBox = await page.getByTestId('book-options-preview-stage').boundingBox();
      await expect
        .poll(async () => (await ornImg.boundingBox())?.width ?? 999)
        .toBeLessThan(spreadBox!.width * 0.4);

      // 4. Ornamental + Above keeps hairline rule; Ornamental + Below replaces hairline rule cleanly!
      await page.getByTestId('select-heading-style').click();
      await page.getByRole('option', { name: /Ornamental/i }).click();
      await expect(page.getByTestId('book-preview-heading-rule')).toHaveCount(1);

      await page.getByTestId('heading-ornament-position-below').click();
      await expect(page.getByTestId('book-preview-heading-rule')).toHaveCount(0);
      await expect(page.getByTestId('book-opt-reason-heading-ornament-rule')).toBeVisible();

      // Behind: full-strength art fades to a legible starting opacity in the same change, centres
      // behind the heading, and the rule returns; Above or Below keeps Opacity off in place.
      const opacity = page.getByTestId('input-heading-ornament-opacity');
      await expect(opacity).toBeDisabled();
      await expect(page.getByTestId('book-opt-reason-ornament-opacity')).toBeVisible();
      await page.getByTestId('heading-ornament-position-behind').click();
      await expect(ornGroup).toHaveAttribute('data-position', 'behind');
      await expect(ornGroup).toHaveAttribute('data-align', 'center');
      await expect(opacity).toBeEnabled();
      await expect(opacity).toHaveValue('30');
      await expect(ornGroup).toHaveAttribute('data-opacity', '0.3');
      await expect(page.getByTestId('book-preview-heading-rule')).toHaveCount(1);
      await page.getByTestId('heading-ornament-position-below').click();
      await expect(opacity).toBeDisabled();
      await expect(page.getByTestId('book-preview-heading-rule')).toHaveCount(0);

      // 5. Extreme height (30mm) visibly scales ornament monotonically inside schematic preview and prints true 30 mm dimension.
      const heightBefore = (await ornImg.boundingBox())!.height;
      const heightInput = page.getByTestId('input-heading-ornament-height');
      const previewStage = page.locator('[data-testid="book-options-preview"] [data-active-link]');
      const ornamentSelect = page.getByTestId('select-heading-ornament');
      await ornamentSelect.hover({ position: { x: 12, y: 12 } });
      await expect(previewStage).toHaveAttribute('data-active-link', 'chapterHeadingOrnament');
      await heightInput.fill('30');
      await heightInput.press('Enter');
      await expect(previewStage).toHaveCount(0);
      await expect
        .poll(async () => (await ornImg.boundingBox())?.height ?? 0)
        .toBeGreaterThan(heightBefore * 1.2);
      await expect(
        page.locator('[data-testid="book-options-preview"] [data-dim="chapterHeadingOrnament"]'),
      ).toHaveText('30 mm');

      // 6. Bidirectional preview link: hover control highlights ornament, click ornament focuses select.
      // The pointer stayed over the selector while the keyboard changed height.
      await ornamentSelect.hover();
      await expect(previewStage).toHaveAttribute('data-active-link', 'chapterHeadingOrnament');
      await page
        .locator('[data-testid="book-options-preview"] [data-link="chapterHeadingOrnament"]')
        .click();
      await expect(page.getByTestId('select-heading-ornament')).toBeFocused();

      // 7. Select low-res PNG ornament -> DPI warning badge surfaces in Book Options, AssetsDialog, & Craft Inspector.
      await page.getByTestId('select-heading-ornament').click();
      await page.getByRole('option', { name: 'tiny-orn' }).click();
      await heightInput.fill('12');
      await heightInput.press('Enter');
      await expect(page.getByTestId('book-opt-heading-ornament-dpi')).toBeVisible({ timeout: 10_000 });
      await expectDialogAuditClean(page, 1366);

      // Close Book Options, verify AssetsDialog shows the heading-ornament badge for tiny-orn, then compile Spread.
      await bookDialog.getByRole('button', { name: 'Close Book Options' }).click();
      await expect(bookDialog).toBeHidden();

      await page.getByTestId('ribbon-tab-file').click();
      await page.getByTestId('ribbon-manage-assets').click();
      await expect(assetsDialog).toBeVisible();
      await expect(page.getByTestId('assets-ornament-heading-badge-tiny-orn')).toHaveText(
        /Chapter heading ornament/i,
      );
      await expectDialogAuditClean(page, 1366);
      await assetsDialog.getByRole('button', { name: 'Close' }).click();
      await expect(assetsDialog).toBeHidden();

      await page.getByTestId('ribbon-tab-typeset').click();
      await page.getByTestId('ribbon-compile-book').click();
      await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
      await expect(page.getByTestId('spread-stage')).toBeVisible();

      await page.getByTestId('status-inspector-toggle').click();
      const inspector = page.getByTestId('craft-inspector');
      await expect(inspector).toBeVisible();
      const imagesHead = inspector.getByTestId('inspector-tab-images');
      if ((await imagesHead.getAttribute('aria-expanded')) !== 'true') {
        await imagesHead.click();
      }
      const imagesSection = inspector.getByTestId('inspector-section-images');
      await expect(imagesSection.getByText(/tiny[- ]orn/i)).toBeVisible();
      await expect(imagesSection.getByText(/Chapter heading ornament/i)).toBeVisible();
      await imagesSection.getByRole('button', { name: /Book Options/i }).first().click();
      await expect(bookDialog).toBeVisible();

      // 8. Reset Defaults clears heading ornament and font cleanly.
      await page.getByTestId('book-options-reset').click();
      await expect(page.getByTestId('select-heading-ornament')).toContainText(/None/i);
      await expect(page.getByTestId('book-preview-heading-ornament')).toHaveCount(0);
      await expect(page.getByTestId('select-heading-style')).toContainText(/Centered/i);
      await expect(page.getByTestId('select-heading-font')).toContainText(/Match body font/i);
    } finally {
      await cleanupUploadedOrnaments(page, uploadedOrnaments, 1366).catch(() => undefined);
    }
  });

  for (const cfg of [
    { locale: 'en', theme: 'light', width: 1366, height: 768 },
    { locale: 'de', theme: 'dark', width: 1366, height: 768 },
    { locale: 'de', theme: 'light', width: 390, height: 844 },
  ] as const) {
    test(`auditLayout clean with active heading ornament: ${cfg.locale} ${cfg.theme} ${cfg.width}x${cfg.height}`, async ({
      page,
    }) => {
      await page.addInitScript(
        ({ locale, theme }) => {
          window.localStorage.setItem('quire.locale', locale);
          window.localStorage.setItem('quire.theme', theme);
        },
        { locale: cfg.locale, theme: cfg.theme },
      );
      await openStudio(page, { width: cfg.width, height: cfg.height });
      await importEpubFromWelcome(page, 'heading-hooks.epub', HEADING_HOOKS_EPUB, 'Heading Hooks Studio');

      const uploadedOrnaments: string[] = [];
      try {
        await page.getByTestId('ribbon-tab-file').click();
        if (cfg.width < 600) {
          await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
        }
        await page.getByTestId('ribbon-manage-assets').click();
        const assetsDialog = page.getByTestId('assets-dialog');
        await expect(assetsDialog).toBeVisible();
        const ornId = `flourish-${cfg.locale}-${cfg.theme}-${cfg.width}`;
        await page.getByTestId('assets-ornament-file').setInputFiles({
          name: `${ornId}.svg`,
          mimeType: 'image/svg+xml',
          buffer: FLOURISH_SVG,
        });
        uploadedOrnaments.push(ornId);
        await expect(page.getByTestId(`asset-thumb-ornaments-${ornId}`)).toBeVisible({
          timeout: 15_000,
        });
        await page.keyboard.press('Escape');
        await expect(assetsDialog).toBeHidden();

        await page.getByTestId('ribbon-tab-typeset').click();
        if (cfg.width < 600) {
          await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
        }
        await page.getByTestId('btn-more-typeset-options').click();
        const bookDialog = page.getByTestId('typeset-craft-dialog');
        await expect(bookDialog).toBeVisible();

        await page.getByTestId('select-heading-ornament').click();
        await page.getByRole('option', { name: ornId }).click();
        await expect(page.getByTestId('book-preview-heading-ornament-img')).toBeVisible({
          timeout: 10_000,
        });

        await expectDialogAuditClean(page, cfg.width);
      } finally {
        await cleanupUploadedOrnaments(page, uploadedOrnaments, cfg.width).catch(() => undefined);
      }
    });
  }
});
