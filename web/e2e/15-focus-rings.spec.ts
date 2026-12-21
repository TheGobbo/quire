import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import { whilePending } from './pendingOperation';
import {
  closeTutorialGuide,
  expectBackLayerReleased,
  importEpubFromWelcome,
  openOptionsSection,
  openStudio,
  openTab,
  startTutorialFromWelcome,
} from './helpers';

/**
 * Ring focus geometry invariants across the Studio shell and dialogs.
 * Pressing Shift (or any keyboard key) turns on `:focus-visible` for the active element:
 * - Interactive controls paint a visible 2px solid outline ring in a colour of its own.
 * - Controls inside clipping ancestors (`overflow !== 'visible'`) paint their entire ring within
 *   every ancestor's clip box (an inside ring, or an outside ring clearing ancestor padding).
 * - A checked switch keeps its ring outside the accent track, with a gap between them.
 * - Fields show focus inside their own border: an inset accent line, no outside ring, and a
 *   transparent outline kept for forced-colors mode.
 * - Non-interactive modal dialog shells (`[data-q-slot="dialog"]`) never paint a focus frame.
 * - Filled primary buttons paint a ring that differs from their fill in both themes (inside the
 *   clipping ribbon; outside, past a gap, in dialog footers).
 */

interface ClipViolation {
  ancestor: string;
  edge: 'left' | 'top' | 'right' | 'bottom';
  clippedPx: number;
}

interface ParsedShadowLayer {
  inset: boolean;
  color: string;
  blurPx: number;
  spreadPx: number;
}

interface FocusRingReport {
  isActive: boolean;
  focusVisible: boolean;
  outlineStyle: string;
  outlineWidth: number;
  outlineOffset: number;
  outlineColor: string;
  backgroundColor: string;
  boxShadow: string;
  haloLayers: ParsedShadowLayer[];
  hasVisibleShadow: boolean;
  /** A solid, non-transparent outline at least 2px wide. */
  ringVisible: boolean;
  /** The ring is drawn inside the control (negative offset). */
  isInsetRing: boolean;
  /** An inset shadow line: how a field shows focus inside its own border. */
  hasFieldMark: boolean;
  clipViolations: ClipViolation[];
}

async function openTutorial(page: Page, viewport = { width: 1366, height: 768 }) {
  await openStudio(page, viewport);
  await startTutorialFromWelcome(page);
  await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
  await closeTutorialGuide(page);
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
    const boxShadow = cs.boxShadow;
    const clipViolations: ClipViolation[] = [];

    const splitLayers = (raw: string): string[] => {
      const t = raw.trim();
      if (!t || t === 'none') return [];
      const out: string[] = [];
      let depth = 0;
      let start = 0;
      for (let i = 0; i < t.length; i += 1) {
        const ch = t[i];
        if (ch === '(') depth += 1;
        else if (ch === ')') depth = Math.max(0, depth - 1);
        else if (ch === ',' && depth === 0) {
          out.push(t.slice(start, i).trim());
          start = i + 1;
        }
      }
      out.push(t.slice(start).trim());
      return out.filter(Boolean);
    };

    const haloLayers: ParsedShadowLayer[] = [];
    for (const layer of splitLayers(boxShadow)) {
      const colorMatch = /^(rgba?\([^)]+\)|color\([^)]+\)|oklch\([^)]+\)|oklab\([^)]+\))/i.exec(layer);
      const color = colorMatch ? colorMatch[1] : '';
      const rest = colorMatch ? layer.slice(colorMatch[0].length) : layer;
      const inset = /\binset\b/i.test(rest);
      const lengths = [...rest.matchAll(/-?\d+(?:\.\d+)?px/g)].map((m) => parseFloat(m[0]));
      const [ox = 0, oy = 0, blurPx = 0, spreadPx = 0] = lengths;
      const transparent = /rgba\(\s*0,\s*0,\s*0,\s*0\s*\)|\/\s*0\s*\)/i.test(color);
      if (ox === 0 && oy === 0 && spreadPx > 0 && !transparent) {
        haloLayers.push({ inset, color, blurPx, spreadPx });
      }
    }

    const hasVisibleShadow = haloLayers.length > 0;
    const hasFieldMark = haloLayers.some((l) => l.inset);
    const outlineTransparent = /rgba\(\s*0,\s*0,\s*0,\s*0\s*\)/i.test(cs.outlineColor);
    const ringVisible = outlineStyle === 'solid' && outlineWidth >= 2 && !outlineTransparent;
    const isInsetRing = ringVisible && outlineOffset < 0;
    const ringReach = ringVisible ? Math.max(0, outlineOffset + outlineWidth) : 0;
    const shadowSpread = haloLayers.reduce((max, l) => (l.inset ? max : Math.max(max, l.spreadPx)), 0);
    const outwardSpread = Math.max(ringReach, shadowSpread);

    if (outwardSpread > 0) {
      const rect = el.getBoundingClientRect();
      const painted = {
        left: rect.left - outwardSpread,
        top: rect.top - outwardSpread,
        right: rect.right + outwardSpread,
        bottom: rect.bottom + outwardSpread,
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
      boxShadow,
      haloLayers,
      hasVisibleShadow,
      ringVisible,
      isInsetRing,
      hasFieldMark,
      clipViolations,
    };
  });
}

async function expectUnclippedFocusRing(page: Page, locator: Locator, label: string) {
  const report = await inspectFocusRing(page, locator);
  expect(report.isActive, `${label}: element received focus`).toBe(true);
  expect(report.focusVisible, `${label}: Shift activated :focus-visible`).toBe(true);
  expect(
    report.ringVisible,
    `${label}: visible ring (${report.outlineStyle} ${report.outlineWidth}px ${report.outlineColor})`,
  ).toBe(true);
  expect(report.clipViolations, `${label}: focus ring stays inside every clipping ancestor`).toEqual([]);
  return report;
}

test('search focuses immediately and leaves the next Tab alone on a phone', async ({ page }) => {
  await openStudio(page, { width: 390, height: 844 });
  const input = page.getByTestId('command-palette-input');
  const clear = page.getByTestId('command-palette-clear');
  await page.keyboard.press('Control+k');
  await expect(input).toBeFocused();
  await page.keyboard.press('Control+k');
  await expectBackLayerReleased(page);
  await expect(page.getByTestId('btn-settings')).toBeFocused();

  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  await page.keyboard.press('Control+k');
  await expect(input).toBeFocused();
  await page.keyboard.type('a');
  await page.keyboard.press('Tab');
  await expect(clear).toBeFocused();
  await page.clock.runFor(32);
  await page.clock.resume();
  await expect(clear).toBeFocused();
});

test.describe('Pending dialog ownership', () => {
  test.use({ serviceWorkers: 'block' });

  async function holdDialog(page: Page, chunk: string) {
    const pattern = new RegExp(`/${chunk}(?:-[^/]+\\.js|\\.tsx)(?:\\?.*)?$`);
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    await page.route(pattern, async (route) => {
      await gate;
      await route.continue();
    });
    const finished = () => page.waitForEvent('requestfinished', (request) => pattern.test(request.url()));
    return { release, finished };
  }

  test('a cold command can be dismissed and reopened without leaving a stale Back entry', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    const { release } = await holdDialog(page, 'AssetsDialog');
    const opener = page.getByTestId('btn-theme-toggle');
    const loading = page.getByTestId('loading-dialog');
    const open = async () => {
      await page.keyboard.press('Control+k');
      const search = page.getByTestId('command-palette-input');
      await expect(search).toBeFocused();
      await search.fill('assets');
      await page.keyboard.press('Enter');
      await expect(loading).toHaveAccessibleName(/Fonts & Ornaments/);
      await expect(loading).toBeFocused();
    };

    await opener.focus();
    try {
      await open();
      await page.keyboard.press('Control+k');
      await expect(loading.getByRole('status', { name: 'Loading…' })).toBeVisible();
      await expect(page.getByTestId('command-palette')).toBeHidden();
      await page.keyboard.press('Tab');
      await expect(loading.locator('[data-q-dialog-dismiss]')).toBeFocused();
      await page.keyboard.press('Escape');
      await expectBackLayerReleased(page);
      await expect(opener).toBeFocused();

      await open();
      await page.goBack();
      await expectBackLayerReleased(page);
      await expect(opener).toBeFocused();
      await open();
    } finally {
      release();
    }

    const assets = page.getByTestId('assets-dialog');
    await expect(assets.locator(':focus')).toHaveCount(1);
    await expect(loading).toHaveCount(0);
    await page.goBack();
    await expect(assets).toBeHidden();
    await expectBackLayerReleased(page);
    await expect(opener).toBeFocused();
  });

  test('a cold ribbon dialog shields the book and cannot resurface over a later command', async ({ page }) => {
    await openStudio(page);
    const title = 'The Bindery Chronicles';
    await importEpubFromWelcome(page, 'focus.epub', buildSampleEpub(), title);
    const { release, finished } = await holdDialog(page, 'BookshelfDialog');
    const input = page.getByTestId('command-palette-input');
    let delivered: ReturnType<typeof finished>;
    const shelf = page.getByTestId('ribbon-open-bookshelf');
    await openTab(page, 'file');
    await shelf.press('Enter');
    const loading = page.getByTestId('loading-dialog');
    try {
      await expect(loading).toHaveAccessibleName(/Bookshelf/);
      await expect(loading).toBeFocused();
      await page.evaluate(() => {
        const transfer = new DataTransfer();
        transfer.items.add(new File(['# A new book'], 'new.md', { type: 'text/markdown' }));
        window.dispatchEvent(new DragEvent('drop', { dataTransfer: transfer, cancelable: true }));
      });
      await expect(loading.getByRole('status', { name: 'Loading…' })).toBeVisible();
      await expect(page.getByRole('dialog')).toHaveCount(1);
      await loading.locator('[data-q-dialog-dismiss]').click();
      await expect(shelf).toBeFocused();
      await page.keyboard.press('Control+k');
      await expect(input).toBeFocused();
      await input.fill('settings');
      delivered = finished();
    } finally {
      release();
    }
    await delivered;
    await page.evaluate(() => new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    }));
    await expect(input).toBeFocused();
    await expect(input).toHaveValue('settings');
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('settings-dialog').locator(':focus')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await expect(shelf).toBeFocused();
    await expect(page.getByTestId('project-title')).toHaveText(title);
    await expect(page.getByRole('dialog')).toHaveCount(0);
  });
});

test('a command returns to the control that launched search through immediate and lazy dialogs', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  for (const [command, opener] of [
    ['settings', 'btn-theme-toggle'],
    ['assets', 'btn-settings'],
    ['assets', 'welcome-import-file'],
    ['bookshelf', 'btn-theme-toggle'],
    ['bookshelf', 'btn-settings'],
  ]) {
    await id(opener).focus();
    await page.keyboard.press('Control+k');
    const search = id('command-palette-input');
    await expect(search).toBeFocused();
    await search.fill(command);
    await expect(id(`palette-item-${command}`)).toHaveAttribute('aria-selected', 'true');
    await page.keyboard.press('Enter');
    const dialog = id(`${command}-dialog`);
    await expect(dialog.locator(':focus')).toHaveCount(1);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(id(opener)).toBeFocused();
  }
});

test('Inspector restores its opener or the Inspector toggle when the opening control is gone', async ({ page }) => {
  await openStudio(page);
  await importEpubFromWelcome(page, 'focus.epub', buildSampleEpub(), 'The Bindery Chronicles');
  const inspector = page.getByTestId('craft-inspector');
  const warnings = page.getByTestId('status-warnings');
  const toggle = page.getByTestId('status-inspector-toggle');
  for (const dismiss of ['Escape', 'button']) {
    const close = async () => {
      await expect(inspector).toBeVisible();
      if (dismiss === 'Escape') await page.keyboard.press('Escape');
      else await page.getByTestId('craft-inspector-close').click();
      await expect(inspector).toBeHidden();
    };
    await warnings.click();
    await close();
    await expect(warnings).toBeFocused();

    await page.keyboard.press('Control+k');
    await page.getByTestId('palette-item-chapter-overrides').click();
    await expect(page.getByTestId('inspector-tab-overrides')).toBeFocused();
    await close();
    await expect(toggle).toBeFocused();
  }
});

test('ribbon search takes the next keystroke and never reclaims focus after Undo', async ({ page }) => {
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await id('input-import-file').setInputFiles({
    name: 'focus.md', mimeType: 'text/markdown', buffer: Buffer.from('# One\n\nFirst\n'),
  });
  await id('view-mode-edit').click();
  const prose = id('block-prose-1-0');
  await prose.click();
  const editor = id('block-editor-1-0');
  await editor.fill('Second');
  const find = id('ribbon-find');
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  await page.keyboard.press('Control+f');
  await page.keyboard.type('needle');
  await expect(find).toHaveValue('needle');
  await expect(editor).toHaveValue('Second');
  await find.press('Escape');
  await page.clock.resume();
  await editor.press('Control+Enter');
  await expect(prose).toHaveText('Second');

  const replace = id('ribbon-find-replace');
  await whilePending(page, 'undo', () => id('btn-undo').click(), async () => {
    await expect(id('text-edit-view')).toHaveAttribute('inert', '');
    await page.keyboard.press('Control+f');
    await expect(find).toBeFocused();
    await replace.focus();
  });
  await expect(prose).toHaveText('First');
  await expect(replace).toBeFocused();
});

test('closing a panel leaves focus in a dialog opened before the next frame', async ({ page }) => {
  await openStudio(page);
  await importEpubFromWelcome(page, 'focus.epub', buildSampleEpub(), 'The Bindery Chronicles');
  const id = (name: string) => page.getByTestId(name);
  await id('ribbon-tab-manuscript').click();
  await page.clock.install();
  for (const [opener, panel] of [
    ['status-warnings', 'craft-inspector'],
    ['ribbon-find-replace', 'find-replace-dialog'],
    ['ribbon-smart-typography', 'smart-typography-dialog'],
  ]) {
    await id(opener).click();
    await expect(id(panel)).toBeVisible();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await page.keyboard.press('Escape');
    await id('btn-settings').press('Enter');
    await page.clock.runFor(32);
    await page.clock.resume();
    await expect(id(panel)).toBeHidden();
    await expect(id('settings-dialog').locator(':focus')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await expect(id('settings-dialog')).toBeHidden();
  }
});

test('phone sheets and the drawer return focus unless the next action already moved it', async ({ page }) => {
  await openStudio(page, { width: 390, height: 844 });
  await importEpubFromWelcome(page, 'focus.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 40_000 });
  await page.clock.install();
  for (const [trigger, layer] of [
    ['ribbon-tab-file', 'phone-ribbon-sheet'],
    ['btn-pill-more', 'pill-more-sheet'],
    ['toggle-left-pane', 'left-pane-drawer'],
  ]) {
    const opener = page.getByTestId(trigger);
    const panel = page.getByTestId(layer);
    for (const moveFocus of [false, true]) {
      await opener.press('Enter');
      await expect(panel).toBeVisible();
      await panel.getByRole('button').first().focus();
      await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
      await page.keyboard.press('Escape');
      const destination = moveFocus ? page.getByTestId('btn-settings') : opener;
      if (moveFocus) await destination.focus();
      await page.clock.runFor(32);
      await page.clock.resume();
      await expect(panel).toBeHidden();
      await expectBackLayerReleased(page);
      await expect(destination).toBeFocused();
    }
  }
});

test('focus-visible rings never clip in ribbons, segmented controls, filmstrips, or switches', async ({
  page,
}) => {
  await openTutorial(page);

  // File tab: leftmost and rightmost ribbon commands inside .toolbarTrack.
  await openTab(page, 'file');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-open-file'), 'File leftmost button');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-style-presets'), 'File rightmost button');

  // Manuscript tab: leftmost and rightmost commands (including Illustrations, which previously clipped).
  await openTab(page, 'manuscript');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-split-books'), 'Manuscript leftmost button');
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-open-images'), 'Manuscript rightmost button');

  // Design tab: top-row switch ring outside the track, inside .toolbarTrack.
  await openTab(page, 'design');
  const topSwitch = await expectUnclippedFocusRing(
    page,
    page.getByTestId('switch-justify'),
    'Design top-row switch',
  );
  expect(topSwitch.isInsetRing, 'switch keeps its focus ring outside the track').toBe(false);
  await expectUnclippedFocusRing(page, page.getByTestId('ribbon-design-fonts'), 'Design Fonts & Ornaments button');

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
  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-open-images').click();
  const imagesDialog = page.getByTestId('images-dialog');
  await expect(imagesDialog).toBeVisible();

  await expectUnclippedFocusRing(
    page,
    imagesDialog.locator('[data-testid^="image-rail-card-"]').first(),
    'Images rail first card',
  );
  await expectUnclippedFocusRing(
    page,
    imagesDialog.getByTestId('image-placement-control').getByRole('radio').first(),
    'Images placement segmented item',
  );

  // Compact viewport: focusing B&W Grayscale switch inside Tone tab keeps outward ring unclipped.
  await page.setViewportSize({ width: 760, height: 700 });
  await imagesDialog.getByTestId('image-tab-image').click();
  const bwSwitch = imagesDialog.getByTestId('image-grayscale-switch');
  const compactSwitchReport = await inspectFocusRing(page, bwSwitch, { center: false });
  expect(
    compactSwitchReport.clipViolations,
    'compact IllustrationsDialog B&W switch ring stays unclipped after focus-scroll',
  ).toEqual([]);
  await page.setViewportSize({ width: 1366, height: 768 });

  await imagesDialog.getByRole('button', { name: 'Close' }).click();
  await expect(imagesDialog).toBeHidden();

  // Book Options dialog: outward switch ring inside .optScroll (overflow-y: auto).
  await openTab(page, 'design');
  await page.getByTestId('btn-more-typeset-options').click();
  const bookOptions = page.getByTestId('typeset-craft-dialog');
  await expect(bookOptions).toBeVisible();
  await openOptionsSection(page, 'heads');
  const optSwitch = await expectUnclippedFocusRing(
    page,
    bookOptions.getByTestId('switch-headers'),
    'Book Options switch',
  );
  expect(optSwitch.isInsetRing, 'dialog switch keeps its focus ring outside the track').toBe(false);
  await bookOptions.locator('[data-q-dialog-dismiss]').click();
  await expect(bookOptions).toBeHidden();

  // Craft Inspector right-hand dock section headers keep unclipped focus rings.
  await page.getByTestId('status-inspector-toggle').click();
  await expect(page.getByTestId('craft-inspector')).toBeVisible();
  await expectUnclippedFocusRing(
    page,
    page.getByTestId('inspector-tab-warnings'),
    'Craft Inspector section header',
  );
  await page.getByTestId('craft-inspector-close').click();
});

test('focus-visible rings never clip on the sheet orientation pair and the Impose preview tools', async ({
  page,
}) => {
  await openTutorial(page);
  await openTab(page, 'print');
  for (const id of ['sheet-orientation-portrait', 'sheet-orientation-landscape']) {
    await expectUnclippedFocusRing(page, page.getByTestId(id), `ribbon ${id}`);
  }
  // Group launchers are 14px tall: each ring clears its icon and stands out on the ribbon.
  for (const [testId, name] of [
    ['ribbon-impose-page-paper', 'Page & Paper launcher'],
    ['ribbon-printer-options', 'Printer & duplex launcher'],
  ] as const) {
    const launcher = page.getByTestId(testId);
    const ring = await expectUnclippedFocusRing(page, launcher, name);
    const fit = await launcher.evaluate((el, offset) => {
      const box = el.getBoundingClientRect();
      const icon = el.querySelector('svg')!.getBoundingClientRect();
      let bg = 'rgba(0, 0, 0, 0)';
      for (let node: Element | null = el.parentElement; node && /rgba\(0, 0, 0, 0\)|transparent/.test(bg); node = node.parentElement) {
        bg = getComputedStyle(node).backgroundColor;
      }
      return {
        // The ring's inner edge is the box grown by the offset; the icon stays within it.
        clear: icon.top >= box.top - offset && icon.bottom <= box.bottom + offset
          && icon.left >= box.left - offset && icon.right <= box.right + offset,
        bg,
      };
    }, ring.outlineOffset);
    expect(fit.clear, `${name}: ring clears its icon`).toBe(true);
    expect(ring.outlineColor, `${name}: ring differs from the ribbon`).not.toBe(fit.bg);
  }

  await page.getByTestId('ribbon-impose-options').click();
  const dialog = page.getByTestId('impose-options-dialog');
  await expect(dialog).toBeVisible();
  await page.getByTestId('impose-preview-sheet').click();
  for (const id of ['toggle-print-guides-dialog', 'btn-rotate-preview', 'impose-preview-side']) {
    await expectUnclippedFocusRing(page, page.getByTestId(id), id);
  }
  await page.getByTestId('impose-options-close').click();
  await page.getByTestId('ribbon-impose-page-paper').click();
  await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
  for (const id of ['sheet-orientation-portrait-dialog', 'sheet-orientation-landscape-dialog']) {
    await expectUnclippedFocusRing(page, page.getByTestId(id), id);
  }
});

test('a checked switch keeps its ring apart from the accent track, and fields show focus inside their border', async ({
  page,
}) => {
  await openTutorial(page);

  await openTab(page, 'design');
  await page.getByTestId('btn-more-typeset-options').click();
  const bookOptions = page.getByTestId('typeset-craft-dialog');
  await expect(bookOptions).toBeVisible();
  await openOptionsSection(page, 'heads');
  const toggle = bookOptions.getByTestId('switch-headers');
  if ((await toggle.getAttribute('aria-checked')) !== 'true') await toggle.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'true');
  const checked = await expectUnclippedFocusRing(page, toggle, 'checked switch');
  expect(checked.isInsetRing, 'checked switch keeps its ring outside the track').toBe(false);
  expect(checked.outlineOffset, 'a gap separates the ring from the checked track').toBeGreaterThan(0);
  expect(checked.outlineColor, 'ring color differs from the checked track').not.toBe(checked.backgroundColor);
  await bookOptions.locator('[data-q-dialog-dismiss]').click();
  if (await bookOptions.getByTestId('dialog-dirty-discard').isVisible()) {
    await bookOptions.getByTestId('dialog-dirty-discard').click();
  }
  await expect(bookOptions).toBeHidden();

  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-find-replace').click();
  const find = page.getByTestId('input-find-text');
  await expect(find).toBeVisible();
  const field = await inspectFocusRing(page, find);
  expect(field.isActive, 'find field received focus').toBe(true);
  expect(field.ringVisible, 'a field draws no ring outside its border').toBe(false);
  expect(field.outlineStyle, 'a field keeps a transparent forced-colors outline').toBe('solid');
  expect(field.hasFieldMark, `a field shows focus inside its border (${field.boxShadow})`).toBe(true);
});

test('modal dialog shells suppress focus-visible outline on Shift', async ({ page }) => {
  await openTutorial(page);

  await openTab(page, 'manuscript');
  await page.getByTestId('ribbon-open-images').click();
  const dialog = page.locator('[data-q-slot="dialog"][data-testid="images-dialog"]');
  await expect(dialog).toBeVisible();

  const report = await inspectFocusRing(page, dialog);
  expect(report.isActive, 'dialog shell received programmatic focus').toBe(true);
  expect(report.focusVisible, 'Shift activated :focus-visible on dialog shell').toBe(true);
  expect(report.outlineStyle, 'dialog shell must not paint a focus frame').toBe('none');
  expect(report.hasVisibleShadow, 'dialog shell must not paint a focus shadow').toBe(false);
});

test('primary buttons paint a focus ring distinct from their fill in both light and dark mode', async ({
  page,
}) => {
  await openTutorial(page);
  await openTab(page, 'design');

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
      `ribbonPrimary (${theme}): ring color must differ from the fill`,
    ).not.toBe(ribbonPrimary.backgroundColor);
    expect(ribbonPrimary.isInsetRing, `ribbonPrimary (${theme}): ring inside the ribbon`).toBe(true);

    // Check a standard .btn-primary in a dialog footer (Split into Books commit action).
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-split-books').click();
    const splitDialog = page.getByTestId('split-books-dialog');
    await expect(splitDialog).toBeVisible();
    await page.getByTestId('split-target-pages').fill('24');
    await page.getByTestId('split-target-pages').blur();
    await page.getByTestId('split-suggest').click();
    await expect(page.getByTestId('confirm-split-books')).toBeEnabled();
    const footerPrimary = await expectUnclippedFocusRing(
      page,
      splitDialog.locator('[data-q-dialog-footer] [data-q-variant="primary"]').last(),
      `dialog footer primary (${theme})`,
    );
    expect(
      footerPrimary.outlineOffset,
      `dialog footer primary (${theme}): a gap separates the ring from the fill`,
    ).toBeGreaterThan(0);
    expect(footerPrimary.isInsetRing, `dialog footer primary (${theme}): ring outside`).toBe(false);

    await splitDialog.locator('[data-q-dialog-dismiss]').click();
    if (await splitDialog.getByTestId('dialog-dirty-discard').isVisible()) {
      await splitDialog.getByTestId('dialog-dirty-discard').click();
    }
    await expect(splitDialog).toBeHidden();
    await openTab(page, 'design');

    if (i === 0) {
      await page.getByTestId('btn-theme-toggle').click();
    }
  }

  expect([...checkedThemes].sort()).toEqual(['dark', 'light']);
});
