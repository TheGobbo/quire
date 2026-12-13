import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openOptionsSection } from './helpers';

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
  offCentreControls: unknown[];
  contrastIssues: unknown[];
  runtimeErrors: string[];
}

/** A notice still up sits over a dialog body's lower edge (e2e 18 states that); layout audits clear it first. */
async function dismissVisibleNotices(page: Page): Promise<void> {
  const dismiss = page.locator('[data-testid="toast-stack"] button').last();
  for (let i = 0; i < 6; i++) {
    if (!(await dismiss.isVisible().catch(() => false))) break;
    await dismiss.click();
  }
  await expect(page.locator('[data-testid="toast-stack"] > *')).toHaveCount(0);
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
      expect(mainAudit.offCentreControls, 'main shell off-centre controls').toEqual([]);
      expect(mainAudit.contrastIssues, 'main shell contrast issues').toEqual([]);
      expect(mainAudit.runtimeErrors, 'main shell runtime errors').toEqual([]);

      // Also smoke-check Book Options dialog at this opposing extreme.
      await page.getByTestId('ribbon-tab-typeset').click();
      const moreBtn = page.getByTestId('btn-more-typeset-options');
      await moreBtn.scrollIntoViewIfNeeded();
      await moreBtn.click();
      const bookDialog = page.getByTestId('typeset-craft-dialog');
      await expect(bookDialog).toBeVisible();

      await dismissVisibleNotices(page);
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
      expect(dialogAudit.offCentreControls, 'book options off-centre controls').toEqual([]);
      expect(dialogAudit.contrastIssues, 'book options contrast issues').toEqual([]);
      expect(dialogAudit.runtimeErrors, 'book options runtime errors').toEqual([]);

      // Split into Books: a footer whose Apply holds a slot for its busy spinner.
      await page.keyboard.press('Escape');
      await expect(bookDialog).toBeHidden();
      await page.getByTestId('ribbon-tab-structure').click();
      await page.getByTestId('ribbon-split-books').click();
      await expect(page.getByTestId('split-books-dialog')).toBeVisible();
      await dismissVisibleNotices(page);
      expect((await auditLayout(page)).offCentreControls, 'split into books off-centre controls').toEqual([]);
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

    const openingGroup = page.getByTestId('book-preview-opening-group');
    const shiftBefore = Number(await openingGroup.getAttribute('data-shift-y'));
    const topSpace = page.getByTestId('input-chapter-top-space');
    await topSpace.fill('40');
    await topSpace.press('Enter');
    await expect
      .poll(async () => Number(await openingGroup.getAttribute('data-shift-y')))
      .toBeGreaterThan(shiftBefore);

    // Switch to Running Heads section (auto-switches preview to Body Spread) and confirm toggling Running Headers removes/adds the header.
    await openOptionsSection(page, 'heads');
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

    // Switch to Sheet preview so `[data-testid="impose-preview-stage"] > [data-tab]` is the live figure.
    await page.getByTestId('impose-preview-sheet').click();
    const stage = page.getByTestId('impose-preview-stage');
    const figure = stage.locator('> [data-tab]');
    await expect(figure).toBeVisible();
    const figBox = await figure.boundingBox();
    expect(figBox, 'real preview figure must be rendered').not.toBeNull();
    expect(figBox!.width, 'target must be the real figure, not a 15px tab icon').toBeGreaterThanOrEqual(
      150,
    );

    // Anti-flicker zero-dim contract (D9): `aria-busy="true"` on the stage never dims or drops
    // contrast of the figure (pending indicator is a delayed corner spinner, not opacity fade).
    const busyOpacity = await stage.evaluate((el) => {
      const fig = el.querySelector<HTMLElement>(':scope > [data-tab]');
      if (!fig) return -1;
      const prev = el.getAttribute('aria-busy');
      el.setAttribute('aria-busy', 'true');
      const op = Number.parseFloat(window.getComputedStyle(fig).opacity);
      if (prev === null) el.removeAttribute('aria-busy');
      else el.setAttribute('aria-busy', prev);
      return Number.isNaN(op) ? -1 : op;
    });
    expect(busyOpacity, 'aria-busy stage must never dim the figure').toBeGreaterThanOrEqual(0.99);

    // Causality + live fast-reply opacity check on the real figure.
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    const sheetFace = page.getByTestId('impose-preview-sheet-face');
    const markupBefore = await sheetFace.innerHTML();
    const minOpacityPromise = stage.evaluate((el) => {
      return new Promise<number>((resolve) => {
        let minOpacity = 1;
        const start = performance.now();
        const sample = () => {
          const fig = el.querySelector<HTMLElement>(':scope > [data-tab]');
          if (fig) {
            const op = Number.parseFloat(window.getComputedStyle(fig).opacity);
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

    // The tip follows the pointer along the target's long side and stays close to it.
    const alongX = targetBox!.width >= targetBox!.height;
    const inset = (len: number) => Math.min(24, len * 0.25);
    const first = alongX
      ? { x: targetBox!.x + inset(targetBox!.width), y: targetBox!.y + targetBox!.height / 2 }
      : { x: targetBox!.x + targetBox!.width / 2, y: targetBox!.y + inset(targetBox!.height) };
    const last = alongX
      ? { x: targetBox!.x + targetBox!.width - inset(targetBox!.width), y: first.y }
      : { x: first.x, y: targetBox!.y + targetBox!.height - inset(targetBox!.height) };
    const centre = (box: { x: number; y: number; width: number; height: number }) =>
      alongX ? box.x + box.width / 2 : box.y + box.height / 2;

    await page.mouse.move(first.x, first.y);
    const tooltip = page.getByRole('tooltip');
    await expect(tooltip).toBeVisible();
    const firstTipBox = (await tooltip.boundingBox())!;
    const firstDistY = Math.min(
      Math.abs(firstTipBox.y - first.y),
      Math.abs(firstTipBox.y + firstTipBox.height - first.y),
    );
    expect(firstDistY, 'pointer-local tip must stay close vertically').toBeLessThanOrEqual(48);

    await page.mouse.move(last.x, last.y);
    await expect
      .poll(async () => {
        const box = await tooltip.boundingBox();
        return box ? centre(box) : 0;
      })
      .toBeGreaterThan(centre(firstTipBox) + 12);

    await imposeDialog.getByRole('button', { name: 'Close' }).click();
    await expect(imposeDialog).toBeHidden();
  });
});
