import { expect, type Locator, type Page, test } from './test';
import { openStudio } from './helpers';

/**
 * Focus-ring geometry and contrast invariants across the Studio shell and dialogs.
 * Pressing Shift (or any keyboard key) turns on `:focus-visible` for the active element:
 * - Interactive controls inside clipping ancestors (`overflow !== 'visible'`) paint their entire
 *   focus ring within every ancestor's clip box (no sliced brackets).
 * - Non-interactive modal dialog shells (`[data-q-slot="dialog"]`) never paint a focus outline.
 * - Filled primary buttons paint an outline distinct from their background in both themes.
 */

interface ClipViolation {
  ancestor: string;
  edge: 'left' | 'top' | 'right' | 'bottom';
  clippedPx: number;
}

interface FocusRingReport {
  isActive: boolean;
  focusVisible: boolean;
  outlineStyle: string;
  outlineWidth: number;
  outlineOffset: number;
  outlineColor: string;
  backgroundColor: string;
  clipViolations: ClipViolation[];
}

async function openTutorial(page: Page, viewport = { width: 1366, height: 768 }) {
  await openStudio(page, viewport);
  await page.getByTestId('welcome-tutorial-book').click();
  await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
  await page.getByTestId('tour-exit').click();
  await expect(page.getByTestId('tour-bar')).toBeHidden();
}

async function inspectFocusRing(
  page: Page,
  locator: Locator,
  opts?: { center?: boolean },
): Promise<FocusRingReport> {
  if (opts?.center !== false) {
    await locator.evaluate((el) => {
      el.scrollIntoView({ block: 'center', inline: 'nearest' });
    });
  }
  await locator.focus();
  await page.keyboard.press('Shift');

  return locator.evaluate((el) => {
    const cs = getComputedStyle(el);
    const outlineStyle = cs.outlineStyle;
    const outlineWidth = parseFloat(cs.outlineWidth) || 0;
    const outlineOffset = parseFloat(cs.outlineOffset) || 0;
    const clipViolations: ClipViolation[] = [];

    if (outlineStyle !== 'none' && outlineWidth > 0) {
      const rect = el.getBoundingClientRect();
      // Outward protrusion beyond the element's border box (0 for inset outlines where offset <= -width).
      const protrude = Math.max(0, outlineOffset + outlineWidth);
      const painted = {
        left: rect.left - protrude,
        top: rect.top - protrude,
        right: rect.right + protrude,
        bottom: rect.bottom + protrude,
      };
      const tol = 0.5;

      for (let anc = el.parentElement; anc; anc = anc.parentElement) {
        const acs = getComputedStyle(anc);
        const clipsX = acs.overflowX !== 'visible';
        const clipsY = acs.overflowY !== 'visible';
        if (!clipsX && !clipsY) continue;

        const ar = anc.getBoundingClientRect();
        const bl = parseFloat(acs.borderLeftWidth) || 0;
        const bt = parseFloat(acs.borderTopWidth) || 0;
        const br = parseFloat(acs.borderRightWidth) || 0;
        const bb = parseFloat(acs.borderBottomWidth) || 0;
        const clipLeft = ar.left + bl;
        const clipTop = ar.top + bt;
        const clipRight = Math.min(ar.right - br, clipLeft + anc.clientWidth);
        const clipBottom = Math.min(ar.bottom - bb, clipTop + anc.clientHeight);
        const label =
          anc.getAttribute('data-testid') ??
          anc.getAttribute('data-q-slot') ??
          (anc.className && typeof anc.className === 'string'
            ? `${anc.tagName.toLowerCase()}.${anc.className.split(/\s+/)[0]}`
            : anc.tagName.toLowerCase());

        if (clipsX && painted.left < clipLeft - tol) {
          clipViolations.push({ ancestor: label, edge: 'left', clippedPx: clipLeft - painted.left });
        }
        if (clipsX && painted.right > clipRight + tol) {
          clipViolations.push({ ancestor: label, edge: 'right', clippedPx: painted.right - clipRight });
        }
        if (clipsY && painted.top < clipTop - tol) {
          clipViolations.push({ ancestor: label, edge: 'top', clippedPx: clipTop - painted.top });
        }
        if (clipsY && painted.bottom > clipBottom + tol) {
          clipViolations.push({ ancestor: label, edge: 'bottom', clippedPx: painted.bottom - clipBottom });
        }
      }
    }

    return {
      isActive: document.activeElement === el,
      focusVisible: el.matches(':focus-visible'),
      outlineStyle,
      outlineWidth,
      outlineOffset,
      outlineColor: cs.outlineColor,
      backgroundColor: cs.backgroundColor,
      clipViolations,
    };
  });
}

async function expectUnclippedFocusRing(page: Page, locator: Locator, label: string) {
  const report = await inspectFocusRing(page, locator);
  expect(report.isActive, `${label}: element received focus`).toBe(true);
  expect(report.focusVisible, `${label}: Shift activated :focus-visible`).toBe(true);
  expect(report.outlineStyle, `${label}: visible outline style`).not.toBe('none');
  expect(report.outlineWidth, `${label}: visible outline width`).toBeGreaterThanOrEqual(2);
  expect(report.clipViolations, `${label}: focus ring stays inside every clipping ancestor`).toEqual([]);
  return report;
}

test('focus-visible rings never clip in ribbons, segmented controls, filmstrips, or switches', async ({
  page,
}) => {
  await openTutorial(page);

  // File tab: leftmost and rightmost ribbon commands inside .toolbarTrack.
  await page.getByTestId('ribbon-tab-file').click();
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-import-epub'), 'File leftmost button');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-manage-assets'), 'File rightmost button');

  // Edit tab: leftmost and rightmost commands (including Illustrations, which previously clipped).
  await page.getByTestId('ribbon-tab-edit').click();
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-find-replace'), 'Edit leftmost button');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-open-images'), 'Edit rightmost button');

  // Typeset tab: top-row outward switch ring inside .toolbarTrack.
  await page.getByTestId('ribbon-tab-typeset').click();
  const topSwitch = await expectUnclippedFocusRing(
    page,
    page.getByTestId('switch-justify'),
    'Typeset top-row switch',
  );
  expect(topSwitch.outlineOffset, 'switch keeps an outward focus ring').toBeGreaterThan(0);

  // Header segmented control items inside .segRoot (overflow-x: auto) and .topBar (overflow-x: hidden).
  await expectUnclippedFocusRing(page, page.getByTestId('view-mode-edit'), 'View switch Edit');
  await expectUnclippedFocusRing(page, page.getByTestId('view-mode-imposed'), 'View switch Sheets');

  // Status bar interactive readout inside .statusMetrics (overflow: hidden).
  await expectUnclippedFocusRing(
    page,
    page.getByTestId('status-open-signatures-map'),
    'Status bar signatures link',
  );

  // Illustrations Studio: filmstrip cards inside .imageRail and placement segmented items.
  await page.getByTestId('ribbon-tab-edit').click();
  await page.getByTestId('ribbon-open-images').click();
  const imagesDialog = page.getByTestId('images-dialog');
  await expect(imagesDialog).toBeVisible();

  await expectUnclippedFocusRing(
    page,
    imagesDialog.locator('[data-testid^="image-card-"]').first(),
    'Images filmstrip first card',
  );
  await expectUnclippedFocusRing(
    page,
    imagesDialog.getByTestId('image-placement-control').getByRole('radio').first(),
    'Images placement segmented item',
  );

  // Compact viewport: focusing B&W Grayscale switch inside scrolling controls pane keeps outward ring unclipped.
  await page.setViewportSize({ width: 760, height: 700 });
  const bwSwitch = imagesDialog.getByRole('switch', { name: 'B&W Grayscale' });
  const compactSwitchReport = await inspectFocusRing(page, bwSwitch, { center: false });
  expect(
    compactSwitchReport.clipViolations,
    'compact ImagesDialog B&W switch ring stays unclipped after focus-scroll',
  ).toEqual([]);
  await page.setViewportSize({ width: 1366, height: 768 });

  await imagesDialog.getByRole('button', { name: 'Close' }).click();
  await expect(imagesDialog).toBeHidden();

  // Book Options dialog: outward switch ring inside .bookOptControls (overflow-y: auto).
  await page.getByTestId('ribbon-tab-typeset').click();
  await page.getByTestId('btn-more-typeset-options').click();
  const bookOptions = page.getByTestId('typeset-craft-dialog');
  await expect(bookOptions).toBeVisible();
  const optSwitch = await expectUnclippedFocusRing(
    page,
    bookOptions.getByTestId('switch-headers'),
    'Book Options switch',
  );
  expect(optSwitch.outlineOffset, 'dialog switch keeps an outward focus ring').toBeGreaterThan(0);
  await bookOptions.locator('[data-q-dialog-dismiss]').click();
  await expect(bookOptions).toBeHidden();

  // Vertical Craft Inspector split handle: 1px hairline paints its focus ring on the 9px ::before hit area.
  await page.getByTestId('status-inspector-toggle').click();
  const splitHandle = page.getByRole('separator', { name: 'Resize Craft Inspector' });
  await expect(splitHandle).toBeVisible();
  await splitHandle.focus();
  await page.keyboard.press('Shift');
  const handleBefore = await splitHandle.evaluate((el) => {
    const cs = getComputedStyle(el, '::before');
    return {
      boxShadow: cs.boxShadow,
      height: parseFloat(cs.height) || 0,
      focusVisible: el.matches(':focus-visible'),
    };
  });
  expect(handleBefore.focusVisible, 'split handle activates :focus-visible on Shift').toBe(true);
  expect(handleBefore.boxShadow, 'vertical split handle paints inset focus ring on ::before').not.toBe(
    'none',
  );
  expect(handleBefore.height, 'vertical split handle ::before hit area is tall enough to show ring').toBeGreaterThanOrEqual(
    8,
  );
});

test('focus-visible rings never clip on the sheet orientation pair and the Impose preview tools', async ({
  page,
}) => {
  await openTutorial(page);
  await page.getByTestId('ribbon-tab-impose').click();
  for (const id of ['sheet-orientation-portrait', 'sheet-orientation-landscape']) {
    await expectUnclippedFocusRing(page, page.getByTestId(id), `ribbon ${id}`);
  }

  await page.getByTestId('ribbon-impose-options').click();
  const dialog = page.getByTestId('impose-options-dialog');
  await expect(dialog).toBeVisible();
  await page.getByTestId('impose-preview-sheet').click();
  for (const id of [
    'toggle-print-guides-dialog',
    'btn-rotate-preview',
    'impose-preview-side',
    'sheet-orientation-portrait-dialog',
    'sheet-orientation-landscape-dialog',
  ]) {
    await expectUnclippedFocusRing(page, page.getByTestId(id), id);
  }
});

test('modal dialog shells suppress focus-visible outline on Shift', async ({ page }) => {
  await openTutorial(page);

  await page.getByTestId('ribbon-tab-edit').click();
  await page.getByTestId('ribbon-open-images').click();
  const dialog = page.locator('[data-q-slot="dialog"][data-testid="images-dialog"]');
  await expect(dialog).toBeVisible();

  const report = await inspectFocusRing(page, dialog);
  expect(report.isActive, 'dialog shell received programmatic focus').toBe(true);
  expect(report.focusVisible, 'Shift activated :focus-visible on dialog shell').toBe(true);
  expect(report.outlineStyle, 'dialog shell must not paint a focus frame').toBe('none');
});

test('primary buttons paint a distinct inset focus outline in both light and dark mode', async ({
  page,
}) => {
  await openTutorial(page);
  await page.getByTestId('ribbon-tab-typeset').click();

  const checkedThemes = new Set<string>();
  for (let i = 0; i < 2; i += 1) {
    const theme = await page.evaluate(() => document.documentElement.dataset.theme ?? 'light');
    checkedThemes.add(theme);

    const ribbonPrimary = await expectUnclippedFocusRing(
      page,
      page.getByTestId('ribbon-compile-book'),
      `ribbonPrimary (${theme})`,
    );
    expect(
      ribbonPrimary.outlineColor,
      `ribbonPrimary (${theme}): outline color must contrast with fill background`,
    ).not.toBe(ribbonPrimary.backgroundColor);
    expect(ribbonPrimary.outlineOffset, `ribbonPrimary (${theme}): inset outline`).toBeLessThan(0);

    // Check a standard .btn-primary in a dialog footer (Auto-Split's commit action).
    await page.getByTestId('ribbon-tab-structure').click();
    await page.getByTestId('ribbon-auto-split').click();
    const splitDialog = page.getByTestId('auto-split-dialog');
    await expect(splitDialog).toBeVisible();
    const footerPrimary = await expectUnclippedFocusRing(
      page,
      splitDialog.locator('[data-q-dialog-footer] [data-q-variant="primary"]').last(),
      `dialog footer primary (${theme})`,
    );
    expect(
      footerPrimary.outlineColor,
      `dialog footer primary (${theme}): outline color must contrast with fill background`,
    ).not.toBe(footerPrimary.backgroundColor);
    expect(footerPrimary.outlineOffset, `dialog footer primary (${theme}): inset outline`).toBeLessThan(0);

    await splitDialog.locator('[data-q-dialog-dismiss]').click();
    await expect(splitDialog).toBeHidden();
    await page.getByTestId('ribbon-tab-typeset').click();

    if (i === 0) {
      await page.getByTestId('btn-theme-toggle').click();
    }
  }

  expect([...checkedThemes].sort()).toEqual(['dark', 'light']);
});
