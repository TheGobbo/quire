import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome } from './helpers';

const SMOKE_EPUB = buildSampleEpub({
  title: 'Matrix Smoke Monograph',
  chapters: 4,
  paragraphsPerChapter: 6,
});

interface HorizontalOverflowEntry {
  tag?: string;
  testId?: string;
  scrollWidth?: number;
  clientWidth?: number;
}

interface BelowFoldEntry {
  containerScrollable?: boolean;
  testId?: string;
}

interface MatrixAuditReport {
  viewport: { width: number; height: number };
  theme: string;
  locale: string;
  clippedControls: unknown[];
  horizontalOverflows: HorizontalOverflowEntry[];
  belowFoldControls: BelowFoldEntry[];
  overlappingControls: unknown[];
  overlayOverlaps: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  runtimeErrors: string[];
}

const auditLayout = (page: Page): Promise<MatrixAuditReport> =>
  page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => MatrixAuditReport } }).__quireAgent.auditLayout(),
  );

test.describe('L6 Matrix Smoke & Interaction Physics @matrix-smoke', () => {
  const EXTREME_CORNERS = [
    { locale: 'en', theme: 'light', width: 1366, height: 768 },
    { locale: 'de', theme: 'dark', width: 1366, height: 768 },
    { locale: 'fr', theme: 'light', width: 390, height: 844 },
    { locale: 'de', theme: 'dark', width: 390, height: 844 },
  ] as const;

  for (const corner of EXTREME_CORNERS) {
    test(`opposing-extreme layout smoke: ${corner.locale} ${corner.theme} ${corner.width}x${corner.height} @matrix-smoke`, async ({
      page,
    }) => {
      await page.addInitScript(
        ({ locale, theme }) => {
          window.localStorage.setItem('quire.locale', locale);
          window.localStorage.setItem('quire.theme', theme);
        },
        { locale: corner.locale, theme: corner.theme },
      );
      await page.setViewportSize({ width: corner.width, height: corner.height });
      await page.goto('/studio');
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

      await importEpubFromWelcome(page, 'matrix-smoke.epub', SMOKE_EPUB, 'Matrix Smoke Monograph');
      await expect(page.getByTestId('status-telemetry')).toBeVisible({ timeout: 20_000 });

      const mainAudit = await auditLayout(page);
      const unexpectedMainOverflows =
        corner.width < 600
          ? mainAudit.horizontalOverflows.filter(
              (o) => !(o.testId ?? '').startsWith('ribbon-panel-'),
            )
          : mainAudit.horizontalOverflows;
      expect(mainAudit.locale).toBe(corner.locale);
      expect(mainAudit.theme).toBe(corner.theme);
      expect(mainAudit.clippedControls, 'main shell clipped controls').toEqual([]);
      expect(unexpectedMainOverflows, 'main shell horizontal overflows').toEqual([]);
      expect(mainAudit.overlappingControls, 'main shell overlapping controls').toEqual([]);
      expect(mainAudit.occludedControls, 'main shell occluded controls').toEqual([]);
      expect(mainAudit.contrastIssues, 'main shell contrast issues').toEqual([]);
      expect(mainAudit.runtimeErrors, 'main shell runtime errors').toEqual([]);

      // Also smoke-check Book Options dialog at this opposing extreme.
      await page.getByTestId('ribbon-tab-typeset').click();
      const moreBtn = page.getByTestId('btn-more-typeset-options');
      await moreBtn.scrollIntoViewIfNeeded();
      await moreBtn.click();
      const bookDialog = page.getByTestId('typeset-craft-dialog');
      await expect(bookDialog).toBeVisible();

      const dialogAudit = await auditLayout(page);
      const unexpectedDialogOverflows =
        corner.width < 600
          ? dialogAudit.horizontalOverflows.filter(
              (o) =>
                !(o.testId ?? '').startsWith('ribbon-panel-') &&
                o.testId !== 'book-options-preview',
            )
          : dialogAudit.horizontalOverflows;
      expect(dialogAudit.clippedControls, 'book options clipped controls').toEqual([]);
      expect(unexpectedDialogOverflows, 'book options horizontal overflows').toEqual([]);
      expect(
        dialogAudit.belowFoldControls.filter((c) => !c.containerScrollable),
        'book options unreachable below-fold controls',
      ).toEqual([]);
      expect(dialogAudit.overlappingControls, 'book options overlapping controls').toEqual([]);
      expect(dialogAudit.overlayOverlaps, 'book options overlay overlaps').toEqual([]);
      expect(dialogAudit.occludedControls, 'book options occluded controls').toEqual([]);
      expect(dialogAudit.contrastIssues, 'book options contrast issues').toEqual([]);
      expect(dialogAudit.runtimeErrors, 'book options runtime errors').toEqual([]);
    });
  }

  test('setting-to-preview causality, pointer-local hover-tip radius, and fast-reply anti-flicker @matrix-smoke', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await importEpubFromWelcome(page, 'physics-smoke.epub', SMOKE_EPUB, 'Matrix Smoke Monograph');

    // 1. Book Options setting-to-preview causality: controls visibly update the live SVG figure.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookDialog = page.getByTestId('typeset-craft-dialog');
    await expect(bookDialog).toBeVisible();

    const headingText = page
      .locator('[data-testid="book-options-preview"] svg [data-link="chapterHeading"] text')
      .first();
    const yBefore = Number(await headingText.getAttribute('y'));
    const topSpace = page.getByTestId('input-chapter-top-space');
    await topSpace.fill('40');
    await topSpace.press('Enter');
    await expect
      .poll(async () => Number(await headingText.getAttribute('y')))
      .toBeGreaterThan(yBefore);

    // Switch to Body tab and confirm toggling Running Headers visibly removes/adds the header SVG group.
    await page.getByTestId('book-preview-body').click();
    const runningHeader = page.getByTestId('book-preview-running-header-left');
    await expect(runningHeader).toBeVisible();
    await page.getByTestId('switch-headers').click();
    await expect(runningHeader).toHaveCount(0);
    await page.getByTestId('switch-headers').click();
    await expect(runningHeader).toBeVisible();

    await bookDialog.getByRole('button', { name: 'Close Book Options' }).click();
    await expect(bookDialog).toBeHidden();

    // 2. Impose Options causality, pointer-local hover-tip radius, and fast-reply anti-flicker.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-options').click();
    const imposeDialog = page.getByTestId('impose-options-dialog');
    await expect(imposeDialog).toBeVisible();

    // Switch to Sheet preview so `[data-testid="impose-preview-stage"] > svg` is the live figure.
    await page.getByTestId('impose-preview-sheet').click();
    const stage = page.getByTestId('impose-preview-stage');
    const figureSvg = stage.locator('> svg');
    await expect(figureSvg).toBeVisible();
    const figBox = await figureSvg.boundingBox();
    expect(figBox, 'real preview SVG figure must be rendered').not.toBeNull();
    expect(figBox!.width, 'target must be the real figure SVG, not a 15px tab icon').toBeGreaterThanOrEqual(
      150,
    );

    // Anti-flicker CSS contract: `[data-stale] > svg` must delay dimming (>= 300ms) so fast replies
    // never flash dimmed. Probe the real stage element's computed transition-delay under `data-stale`.
    const staleDelayMs = await stage.evaluate((el) => {
      const svg = el.querySelector<SVGSVGElement>(':scope > svg');
      if (!svg) return -1;
      const hadStale = el.hasAttribute('data-stale');
      el.setAttribute('data-stale', '');
      const rawDelay = window.getComputedStyle(svg).transitionDelay;
      if (!hadStale) el.removeAttribute('data-stale');
      const sec = Number.parseFloat(rawDelay);
      return Number.isNaN(sec) ? 0 : sec * 1000;
    });
    expect(staleDelayMs, '[data-stale] > svg must hold off dimming for fast replies').toBeGreaterThanOrEqual(
      300,
    );

    // Causality + live fast-reply opacity check on the real figure SVG.
    const sheetFace = page.getByTestId('impose-preview-sheet-face');
    const markupBefore = await sheetFace.innerHTML();
    const minOpacityPromise = stage.evaluate((el) => {
      return new Promise<number>((resolve) => {
        let minOpacity = 1;
        const start = performance.now();
        const sample = () => {
          const svg = el.querySelector<SVGSVGElement>(':scope > svg');
          if (svg) {
            const op = Number.parseFloat(window.getComputedStyle(svg).opacity);
            if (!Number.isNaN(op)) minOpacity = Math.min(minOpacity, op);
          }
          if (performance.now() - start >= 150) {
            resolve(minOpacity);
          } else {
            window.requestAnimationFrame(sample);
          }
        };
        window.requestAnimationFrame(sample);
      });
    });

    await page.getByTestId('select-mark-tone').click();
    await page.getByRole('option', { name: /Light gray/i }).click();
    await expect.poll(() => sheetFace.innerHTML()).not.toBe(markupBefore);
    const minOpacity = await minOpacityPromise;
    expect(minOpacity, 'fast live preview update must not dim-flicker within 150ms').toBeGreaterThanOrEqual(0.99);

    // 3. Pointer-local hover-tip radius check on a real `data-q-tip-place="pointer"` target:
    //    hovering near the left and right ends must anchor the tooltip locally near each pointer point.
    await page.getByTestId('impose-preview-creep-tab').click();
    await page.getByTestId('impose-preview-creep-view-edge').click();
    const pointerTipTarget = stage.locator('[data-q-tip-place="pointer"][data-q-tip]').first();
    await expect(pointerTipTarget).toBeVisible();
    const targetBox = await pointerTipTarget.boundingBox();
    expect(targetBox).not.toBeNull();

    const leftX = targetBox!.x + Math.min(24, targetBox!.width * 0.25);
    const rightX = targetBox!.x + targetBox!.width - Math.min(24, targetBox!.width * 0.25);
    const midY = targetBox!.y + targetBox!.height / 2;

    await page.mouse.move(leftX, midY);
    const tooltip = page.getByRole('tooltip');
    await expect(tooltip).toBeVisible();
    const leftTipBox = (await tooltip.boundingBox())!;
    const leftDistY = Math.min(Math.abs(leftTipBox.y - midY), Math.abs(leftTipBox.y + leftTipBox.height - midY));
    expect(leftDistY, 'pointer-local tip must stay close vertically').toBeLessThanOrEqual(48);

    await page.mouse.move(rightX, midY);
    await expect
      .poll(async () => {
        const box = await tooltip.boundingBox();
        return box ? box.x + box.width / 2 : 0;
      })
      .toBeGreaterThan(leftTipBox.x + leftTipBox.width / 2 + 12);

    await imposeDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imposeDialog).toBeHidden();
  });
});
