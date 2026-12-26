import { readFileSync } from 'node:fs';
import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf, buildZip, extractZipEntries } from './fixtures';
import {
  chooseExport,
  closeTutorialGuide,
  dismissVisibleNotices,
  downloadCalibrationSheet,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openOptionsSection,
  openPagePaper,
  openStudio,
  openTab,
  readDownloadBuffer,
  settleRibbon,
  showSignaturesView,
  startTutorialFromWelcome,
} from './helpers';

/**
 * The ribbon grammar (web/src/ui/QToolbar.tsx), measured on every tab with a book open:
 * uniform-width commands (`--q-ribbon-btn-w` or `--q-ribbon-btn-w-wide`) with up to two-line
 * labels, one icon row and a shared text centre for one- and two-line commands in every tab,
 * one group-label baseline, equal clear space on both sides of each separator (measured both box
 * to box and ink to ink: a plain command's ink is its icon and label, a field's or a segmented
 * control's is its box),
 * switch stacks inside the body, one width for ribbon number fields, no group that holds a single
 * plain command, no titles above ribbon fields, and no horizontal scroll at 1366.
 */

const TABS = ['file', 'manuscript', 'design', 'print'] as const;
const MIN_SEPARATOR_SPACE = 8;
/** Ink edges round to whole pixels and glyphs carry side bearings. */
const INK_TOLERANCE = 2;

interface TabMetrics {
  tab: string;
  overflow: number;
  btnW: number;
  btnWWide: number;
  commands: {
    id: string;
    width: number;
    iconTop: number;
    textCenter: number;
    textOffset: number;
    labelBottom: number;
    lines: number;
    clipped: boolean;
  }[];
  groupLabelBottoms: number[];
  bodies: { top: number; height: number }[];
  separators: { before: number; after: number }[];
  inkSeparators: { before: number; after: number }[];
  switchStacks: { tops: number[]; top: number; bottom: number }[];
  numberWidths: number[];
  thinGroups: string[];
  tallFields: string[];
  pinnedRight: number | null;
}

function measureTab(page: Page, tab: string): Promise<TabMetrics> {
  return page.evaluate((tabId) => {
    const toolbar = document.querySelector<HTMLElement>(`[data-testid="ribbon-panel-${tabId}"]`)!;
    const rect = (el: Element) => el.getBoundingClientRect();
    const rootStyle = getComputedStyle(document.documentElement);
    const readTokenPx = (name: string) => {
      const raw = rootStyle.getPropertyValue(name).trim();
      const px = Number.parseFloat(raw);
      if (!Number.isFinite(px) || px <= 0) {
        throw new Error(`Missing or invalid ribbon CSS token ${name}: ${JSON.stringify(raw)}`);
      }
      return px;
    };
    // Every tab but Design uses compact widths. A tab's own CSS cannot redefine its expected width.
    const compactTab = tabId !== 'design' && matchMedia('(max-width: 1180px)').matches;
    const btnW = readTokenPx(compactTab ? '--q-ribbon-btn-w-compact' : '--q-ribbon-btn-w');
    const btnWWide = readTokenPx(compactTab ? '--q-ribbon-btn-w-compact-wide' : '--q-ribbon-btn-w-wide');
    const commands = [
      ...toolbar.querySelectorAll<HTMLElement>(
        '[data-q-slot="button"][data-q-variant="ribbon"], [data-q-slot="button"][data-q-variant="ribbonPrimary"]',
      ),
    ].map((btn) => {
      const label = btn.querySelector<HTMLElement>('[data-q-slot="ribbon-label"]')!;
      const icon = btn.firstElementChild!;
      const range = document.createRange();
      range.selectNodeContents(label);
      const clientRects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
      const lineTops = new Set(clientRects.map((r) => Math.round(r.top)));
      const text = range.getBoundingClientRect();
      const textCenter = (text.top + text.bottom) / 2;
      const slot = rect(label);
      return {
        id: btn.dataset.testid ?? label.textContent ?? '',
        width: rect(btn).width,
        iconTop: rect(icon).top,
        textCenter,
        textOffset: textCenter - (slot.top + slot.bottom) / 2,
        labelBottom: slot.bottom,
        lines: lineTops.size,
        clipped: label.scrollWidth > label.clientWidth + 1 || btn.scrollWidth > btn.clientWidth + 1,
      };
    });
    const groups = [...toolbar.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-group"]')];
    const controlSelector =
      '[data-q-slot="input-field"], [data-q-slot="button"], [data-q-slot="select"], [data-q-slot="number-input"], [data-q-slot="switch"], [data-q-slot="segmented-control"]';
    const thinGroups = groups
      .filter((group) => {
        const controls = group.querySelectorAll(controlSelector);
        const outputCommand =
          group.hasAttribute('data-q-pinned') &&
          controls.length === 1 &&
          controls[0].getAttribute('data-q-variant') === 'ribbonPrimary';
        return controls.length < 2 && !outputCommand;
      })
      .map((g) => g.querySelector('[data-q-slot="ribbon-group-label"]')?.textContent ?? '');
    // Groups that do not fit scroll inside the track; a pinned group follows the track outside it.
    const track = toolbar.querySelector<HTMLElement>('[data-q-slot="ribbon-track"]');
    const overflow = track ? track.scrollWidth - track.clientWidth : toolbar.scrollWidth - toolbar.clientWidth;
    // The separator before a pinned group follows the track; while the track fits its groups, the
    // space is measured from the last group in it, as for any other separator.
    const before = (sep: Element) => {
      const prev = sep.previousElementSibling!;
      if (prev.matches('[data-q-slot="ribbon-track-wrap"]') && overflow <= 0) {
        return [...prev.querySelectorAll('[data-q-slot="ribbon-group"]')].at(-1)!;
      }
      return prev;
    };
    const separators = [...toolbar.querySelectorAll('[data-q-slot="ribbon-separator"]')].map((sep) => {
      const s = rect(sep);
      return {
        before: s.left - rect(before(sep)).right,
        after: rect(sep.nextElementSibling!).left - s.right,
      };
    });
    // Visible ink of a group body: a plain (unfilled) button draws only its icon and label; a
    // filled button, a field and a switch row draw their box.
    const inkEdges = (group: Element) => {
      // A track that scrolls ends at its own edge (or its scroll button).
      if (group.matches('[data-q-slot="ribbon-track-wrap"]')) return rect(group);
      const rects: DOMRect[] = [];
      group.querySelector('[data-q-slot="ribbon-group-body"]')!.querySelectorAll<HTMLElement>(controlSelector).forEach((el) => {
        if (el.dataset.qSlot === 'button' && el.parentElement?.closest('[data-q-slot="select"], [data-q-slot="number-input"]')) return;
        const variant = el.dataset.qVariant;
        if (el.dataset.qSlot === 'button' && (variant === 'ribbon' || variant === 'ghost')) {
          el.querySelectorAll('svg, [data-q-slot="ribbon-label"]').forEach((c) => rects.push(rect(c)));
        } else {
          rects.push(rect(el));
        }
      });
      const visible = rects.filter((r) => r.width > 0);
      return { left: Math.min(...visible.map((r) => r.left)), right: Math.max(...visible.map((r) => r.right)) };
    };
    const inkSeparators = [...toolbar.querySelectorAll('[data-q-slot="ribbon-separator"]')].map((sep) => {
      const s = rect(sep);
      return {
        before: s.left - inkEdges(before(sep)).right,
        after: inkEdges(sep.nextElementSibling!).left - s.right,
      };
    });
    const stackParents = new Set(
      [...toolbar.querySelectorAll('[data-q-slot="switch"]')].map((sw) => sw.parentElement!),
    );
    const switchStacks = [...stackParents].map((stack) => {
      const body = rect(stack.closest('[data-q-slot="ribbon-group-body"]')!);
      return {
        tops: [...stack.querySelectorAll(':scope > [data-q-slot="switch"]')].map((sw) => rect(sw).top - body.top),
        top: rect(stack).top - body.top,
        bottom: body.bottom - rect(stack).bottom,
      };
    });
    const numberWidths = [...toolbar.querySelectorAll('[data-q-slot="number-input"]')].map((f) => rect(f).width);
    // A field with a title above it is taller than one control row.
    const tallFields = [
      ...toolbar.querySelectorAll<HTMLElement>('[data-q-slot="select"], [data-q-slot="number-input"]'),
    ]
      .filter((f) => rect(f).height > 32)
      .map((f) => f.querySelector('[data-testid]')?.getAttribute('data-testid') ?? '?');
    const pinned = toolbar.querySelector('[data-q-pinned]');
    return {
      tab: tabId,
      overflow,
      btnW,
      btnWWide,
      commands,
      groupLabelBottoms: groups.map((g) => rect(g.querySelector('[data-q-slot="ribbon-group-label"]')!).bottom),
      bodies: groups.map((g) => {
        const b = rect(g.querySelector('[data-q-slot="ribbon-group-body"]')!);
        return { top: b.top, height: b.height };
      }),
      separators,
      inkSeparators,
      switchStacks,
      numberWidths,
      thinGroups,
      tallFields,
      pinnedRight: pinned ? rect(pinned).right : null,
    };
  }, tab);
}

/** Waits for the track to stop: scrolling is smooth, and labels refit in the next frame. */
async function settledRibbon(track: Locator) {
  let last = '';
  await expect
    .poll(async () => {
      const now = await track.evaluate((el) => `${el.scrollLeft} ${el.scrollWidth} ${el.clientWidth}`);
      const settled = now === last;
      last = now;
      return settled;
    })
    .toBe(true);
}

for (const viewport of [
  { width: 1366, height: 768 },
  { width: 1024, height: 768 },
]) {
  test(`ribbon grammar holds on every tab at ${viewport.width}px`, async ({ page }) => {
    await openStudio(page, viewport);
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');

    let reference: {
      iconTop: number;
      textCenter: number;
      labelBottom: number;
      groupLabelBottom: number;
      body: { top: number; height: number };
      separatorSpace: number;
      inkSpace: number | null;
      switchTops: number[] | null;
    } | null = null;
    let tabStrip: number[] | null = null;
    const numberWidths: number[] = [];
    for (const tab of TABS) {
      await page.getByTestId(`ribbon-tab-${tab}`).click();
      const panel = page.getByTestId(`ribbon-panel-${tab}`);
      await expect(panel).toBeVisible();

      // The selected tab is bold, but no tab in the strip moves when another one is selected.
      const strip = await Promise.all(
        TABS.map(async (id) => (await page.getByTestId(`ribbon-tab-${id}`).boundingBox())!.x),
      );
      tabStrip ??= strip;
      strip.forEach((x, i) =>
        expect(Math.abs(x - tabStrip![i]), `${tab} selected: ${TABS[i]} tab stays put`).toBeLessThanOrEqual(0.5),
      );
      const m = await measureTab(page, tab);

      expect(m.commands.length, `${tab}: ribbon commands`).toBeGreaterThan(0);
      for (const c of m.commands) {
        expect(c.lines, `${tab}/${c.id}: label at least one line`).toBeGreaterThanOrEqual(1);
        expect(c.lines, `${tab}/${c.id}: label within two lines`).toBeLessThanOrEqual(2);
        expect(c.clipped, `${tab}/${c.id}: label not clipped`).toBe(false);
        expect(Math.abs(c.textOffset), `${tab}/${c.id}: visible words centred in label`).toBeLessThanOrEqual(1);
        const matchesTokenWidth =
          Math.abs(c.width - m.btnW) <= 1 || Math.abs(c.width - m.btnWWide) <= 1;
        expect(
          matchesTokenWidth,
          `${tab}/${c.id}: width ${c.width}px matches --q-ribbon-btn-w (${m.btnW}px) or --q-ribbon-btn-w-wide (${m.btnWWide}px)`,
        ).toBe(true);
      }
      reference ??= {
        iconTop: m.commands[0].iconTop,
        textCenter: m.commands[0].textCenter,
        labelBottom: m.commands[0].labelBottom,
        groupLabelBottom: m.groupLabelBottoms[0],
        body: m.bodies[0],
        separatorSpace: m.separators[0]?.before ?? 0,
        inkSpace: null,
        switchTops: null,
      };
      for (const c of m.commands) {
        expect(Math.abs(c.iconTop - reference.iconTop), `${tab}/${c.id}: icon row`).toBeLessThanOrEqual(1);
        expect(
          Math.abs(c.textCenter - reference.textCenter),
          `${tab}/${c.id}: visible text centre`,
        ).toBeLessThanOrEqual(1);
        expect(Math.abs(c.labelBottom - reference.labelBottom), `${tab}/${c.id}: label slot bottom`).toBeLessThanOrEqual(1);
      }
      for (const bottom of m.groupLabelBottoms) {
        expect(Math.abs(bottom - reference.groupLabelBottom), `${tab}: group label baseline`).toBeLessThanOrEqual(1);
      }
      for (const body of m.bodies) {
        expect(Math.abs(body.top - reference.body.top), `${tab}: group body top`).toBeLessThanOrEqual(1);
        expect(Math.abs(body.height - reference.body.height), `${tab}: group body height`).toBeLessThanOrEqual(1);
      }
      expect(m.separators.length, `${tab}: a separator between each pair of groups`).toBe(m.bodies.length - 1);
      for (const s of m.separators) {
        expect(Math.abs(s.before - s.after), `${tab}: separator space is equal on both sides`).toBeLessThanOrEqual(1);
        expect(Math.min(s.before, s.after), `${tab}: separator clear space`).toBeGreaterThanOrEqual(
          MIN_SEPARATOR_SPACE - 0.5,
        );
        expect(Math.abs(s.before - reference.separatorSpace), `${tab}: same separator space as every tab`).toBeLessThanOrEqual(1);
      }
      for (const s of m.inkSeparators) {
        reference.inkSpace ??= s.before;
        expect(Math.abs(s.before - s.after), `${tab}: separator ink space is equal on both sides`).toBeLessThanOrEqual(
          INK_TOLERANCE,
        );
        expect(Math.abs(s.before - reference.inkSpace), `${tab}: same separator ink space as every tab`).toBeLessThanOrEqual(
          INK_TOLERANCE,
        );
      }
      for (const stack of m.switchStacks) {
        expect(Math.min(stack.top, stack.bottom), `${tab}: switch stack inside the group body`).toBeGreaterThanOrEqual(-0.5);
        reference.switchTops ??= stack.tops;
        if (stack.tops.length === reference.switchTops.length) {
          stack.tops.forEach((top, i) =>
            expect(Math.abs(top - reference!.switchTops![i]), `${tab}: switch row ${i + 1} at the same y in every tab`).toBeLessThanOrEqual(1),
          );
        }
      }
      numberWidths.push(...m.numberWidths);
      expect(m.thinGroups, `${tab}: groups with fewer than two controls`).toEqual([]);
      expect(m.tallFields, `${tab}: ribbon fields with a title above them`).toEqual([]);
      if (viewport.width >= 1366) {
        expect(m.overflow, `${tab}: no horizontal scroll`).toBeLessThanOrEqual(0);
      }
      if (m.pinnedRight !== null) {
        expect(m.pinnedRight, `${tab}: output group on screen`).toBeLessThanOrEqual(viewport.width);
      }
    }

    // Picking another paper size never reflows the ribbon: the sheet select reserves its widest option.
    const sheetSelect = page.getByTestId('select-sheet-preset');
    const widths: number[] = [];
    for (const name of [/^Tabloid/, /^A4/]) {
      await sheetSelect.click();
      await page.getByRole('option', { name }).click();
      await expect(sheetSelect).toContainText(name);
      widths.push((await sheetSelect.boundingBox())!.width);
    }
    expect(Math.abs(widths[0] - widths[1]), 'sheet select keeps one width').toBeLessThanOrEqual(0.5);

    const sheetRow = await expectCustomSheetRow(page, 'Custom (mm)');
    numberWidths.push(sheetRow[2].width, sheetRow[3].width);
    expect(
      Math.max(...numberWidths) - Math.min(...numberWidths),
      'ribbon number fields share one width in every tab',
    ).toBeLessThanOrEqual(0.5);

    // The same rule for the page size select in Page & Paper: picking a size never moves the
    // fields after it.
    const pagePaper = await openPagePaper(page);
    const trimSelect = pagePaper.getByTestId('select-trim-preset-dialog');
    const trimWidths: number[] = [];
    for (const name of [/^Trade/, /^A5/]) {
      await trimSelect.click();
      await page.getByRole('option', { name }).click();
      await expect(trimSelect).toContainText(name);
      trimWidths.push((await trimSelect.boundingBox())!.width);
    }
    expect(Math.abs(trimWidths[0] - trimWidths[1]), 'trim select keeps one width').toBeLessThanOrEqual(0.5);
    await page.getByTestId('page-paper-close').click();
    await expect(pagePaper).toBeHidden();
  });
}

test('reopened fractional values fit each ribbon and survive leaving the fields', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const expectNumbersFit = async (surface: Locator, fieldId: string, where: string) => {
    const widths = await surface.locator('[data-q-slot="number-input"] input').evaluateAll(
      (fields) => fields.map((el) => ({
        id: el.dataset.testid,
        overflow: el.scrollWidth - el.clientWidth,
      })),
    );
    expect(widths.map((field) => field.id), where).toContain(fieldId);
    expect(widths.filter((field) => field.overflow > 0), where).toEqual([]);
  };
  const exportBook = async () => {
    const [download] = await Promise.all([
      page.waitForEvent('download'), (await chooseExport(page, 'quire')).click(),
    ]);
    const entries = extractZipEntries(await readDownloadBuffer(download));
    return { entries, manifest: entries.find((entry) => entry.name === 'project.json')! };
  };
  await openStudio(page);
  const title = 'Fractional sizes';
  await importEpubFromWelcome(page, 'book.epub', buildSampleEpub({ title, chapters: 1 }), title);
  const { entries, manifest } = await exportBook();
  const project = JSON.parse(manifest.data.toString());
  const volume = project.volumes[0];
  // A typed page, which keeps no margin anchor: a new book's Fit page would refit to the paper.
  delete volume.layout.margin_anchor;
  Object.assign(volume.layout, {
    page_size: 'fixed',
    trim_width_mm: 130.37525, trim_height_mm: 202.375, margin_inner_mm: 18.375,
    font_size_pt: 11.25, leading_pt: 13.75, indent_em: 1.125,
  });
  Object.assign(volume.imposition, { sheet_width_mm: 297.625, sheet_height_mm: 210.125 });
  manifest.data = Buffer.from(JSON.stringify(project));
  await id('ribbon-close-book').click();
  await expect(id('welcome-dropzone')).toBeVisible();
  await id('input-import-file').setInputFiles({
    name: 'fractions.quire', mimeType: 'application/zip', buffer: buildZip(entries),
  });
  await expect(id('project-title')).toHaveText(title);
  for (const width of [1366, 1241, 1200, 1024]) {
    await page.setViewportSize({ width, height: 768 });
    for (const tab of ['design', 'print'] as const) {
      await id(`ribbon-tab-${tab}`).click();
      const panel = id(`ribbon-panel-${tab}`);
      const typeset = tab === 'design';
      const fieldId = typeset ? 'input-font-size' : 'input-sheet-width';
      const field = id(fieldId);
      await expect(field).toHaveValue(typeset ? '11.25' : '297.625');
      await page.evaluate(() => document.fonts.ready);
      await expectNumbersFit(panel, fieldId, `${width}px ${tab} fractional values`);
      expect((await measureTab(page, tab)).overflow, `${width}px ${tab} track`).toBe(0);
      await field.focus();
      await field.press('Tab');
    }
    const pagePaper = await openPagePaper(page);
    const trimWidth = id('input-trim-width-dialog');
    await expect(trimWidth).toHaveValue('130.375');
    await expectNumbersFit(pagePaper, 'input-trim-width-dialog', `${width}px page & paper dialog`);
    await trimWidth.focus();
    await trimWidth.hover();
    await expect(id('hover-tooltip')).toContainText('130.37525');
    await trimWidth.press('Tab');
    await expect(id('input-sheet-width-dialog')).toHaveValue('297.625');
    await expectNumbersFit(pagePaper, 'input-sheet-width-dialog', `${width}px sheet dialog`);
    await id('page-paper-close').click();
    await expect(pagePaper).toBeHidden();
  }
  await openPagePaper(page);
  await id('input-trim-width-dialog').fill(String(volume.layout.trim_width_mm));
  await id('input-trim-width-dialog').press('Enter');
  await id('page-paper-close').click();
  const saved = JSON.parse((await exportBook()).manifest.data.toString()).volumes[0];
  expect(saved.layout).toEqual(volume.layout);
  expect(saved.imposition).toEqual(volume.imposition);
});

/**
 * Custom sheet: the size select over the fold select, W over H beside them, the orientation pair
 * beside W. Every control is one field tall and each row keeps one top edge. Returns the measured
 * controls; the W/H fields are entries 2 and 3.
 */
async function expectCustomSheetRow(page: Page, customLabel: string) {
  await page.getByTestId('select-sheet-preset').click();
  await page.getByRole('option', { name: customLabel }).click();
  await expect(page.getByTestId('input-sheet-width')).toBeVisible();
  const ids = [
    'select-sheet-preset',
    'sheet-orientation-control',
    'input-sheet-width',
    'input-sheet-height',
    'select-impose-format',
  ] as const;
  const boxes = await page.getByTestId('ribbon-panel-print').evaluate((panel, list) => {
    const box = (sel: string) => {
      const el = panel.querySelector(`[data-testid="${sel}"]`)!;
      return (el.closest('[data-q-slot="number-input"]') ?? el).getBoundingClientRect();
    };
    return list.map((id) => {
      const r = box(id);
      return { id, top: r.top, left: r.left, right: r.right, height: r.height, width: r.width };
    });
  }, ids);
  const [size, orientation, w, h, fold] = boxes;
  for (const c of boxes) {
    expect(Math.abs(c.height - size.height), `${c.id}: one field height`).toBeLessThanOrEqual(0.5);
  }
  for (const c of [orientation, w]) {
    expect(Math.abs(c.top - size.top), `${c.id}: top edge on the first row`).toBeLessThanOrEqual(0.5);
  }
  expect(Math.abs(h.top - fold.top), 'H on the fold row').toBeLessThanOrEqual(0.5);
  expect(fold.top, 'fold below the size select').toBeGreaterThan(size.top + size.height);
  expect(Math.abs(h.left - w.left), 'H under W').toBeLessThanOrEqual(0.5);
  expect(w.left, 'W after the selects').toBeGreaterThanOrEqual(Math.max(size.right, fold.right));
  expect(orientation.left, 'orientation after W').toBeGreaterThanOrEqual(w.right);
  return boxes;
}

type Catalog = Record<string, string>;
const readCatalog = (rel: string): Catalog =>
  JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8')) as Catalog;
const ALL_LOCALES = SUPPORTED_LOCALES.map(({ code }) => code);
const CATALOGS = Object.fromEntries(
  ALL_LOCALES.map((locale) => [locale, readCatalog(`../src/i18n/locales/${locale}.json`)]),
);

/** Tutorial book open, tutorial closed: its rail would take the right of the workspace. */
async function openTutorial(page: Page, viewport: { width: number; height: number }) {
  await openStudio(page, viewport);
  await startTutorialFromWelcome(page);
  await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
  await closeTutorialGuide(page);
}

/** The `auditLayout()` findings these tests read; each entry names the control it points at. */
interface BarAudit {
  overlappingControls: unknown[];
  occludedControls: unknown[];
  clippedControls: unknown[];
  offCentreControls: unknown[];
}
const auditLayout = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => BarAudit } }).__quireAgent.auditLayout(),
  );

/** Header and ribbon findings from `auditLayout()` that a narrow window must never produce. */
async function expectCleanBars(page: Page, where: string) {
  const audit = await auditLayout(page);
  expect(audit.overlappingControls, `${where}: overlapping bar controls`).toEqual([]);
  expect(audit.occludedControls, `${where}: occluded controls`).toEqual([]);
  expect(audit.clippedControls, `${where}: clipped controls`).toEqual([]);
}

/** The pinned output group sits on screen, after the scrolling track and clear of it. */
async function pinnedClearOfTrack(page: Page, tab: string) {
  return page.getByTestId(`ribbon-panel-${tab}`).evaluate((toolbar) => {
    const pinned = toolbar.querySelector('[data-q-pinned]');
    if (!pinned) return null;
    const wrap = toolbar.querySelector('[data-q-slot="ribbon-track-wrap"]')!.getBoundingClientRect();
    const box = pinned.getBoundingClientRect();
    return { gap: box.left - wrap.right, right: box.right };
  });
}

for (const locale of ALL_LOCALES) {
  test.describe(`touch ribbon with larger text in ${locale}`, () => {
    test.use({ locale, hasTouch: true });

    test('history stays clickable and every command keeps its two-line slot as the font changes', async ({ page }) => {
      const id = (key: string) => page.getByTestId(key);
      const title = 'The making of an illustrated edition and its companion volume';
      await openStudio(page, { width: 1024, height: 768 });
      await importEpubFromWelcome(page, 'book.epub', buildSampleEpub({ title, chapters: 3 }), title);
      await id('toggle-exclude-2').tap();
      await expect(id('excluded-badge-2')).toBeVisible();
      await page.keyboard.press('Control+z');
      await expect(id('btn-redo')).toBeEnabled();
      // A tab on Spread, so the Text view first draws at the new size when Manuscript opens it.
      await id('ribbon-tab-design').tap();
      const initial = (await id('top-bar').boundingBox())!.height;
      // Resize the active tab after load. A browser text preference can change with no window resize.
      await page.evaluate(async () => {
        await document.fonts.ready;
        document.documentElement.style.fontSize = '20px';
      });
      await settleRibbon(page);
      const redo = (await id('btn-redo').boundingBox())!;
      await page.touchscreen.tap(redo.x + redo.width / 2, redo.y + redo.height / 2);
      await expect(id('excluded-badge-2')).toBeVisible();
      await dismissVisibleNotices(page);

      const icons: number[] = [];
      const labels: number[] = [];
      const captions: number[] = [];
      for (const tab of TABS) {
        await id(`ribbon-tab-${tab}`).tap();
        await expect(id(`ribbon-panel-${tab}`)).toBeVisible();
        await settleRibbon(page);
        const m = await measureTab(page, tab);
        await expectCleanBars(page, tab);
        for (const c of m.commands) {
          expect(c.clipped, c.id).toBe(false);
          expect(c.lines, c.id).toBeLessThanOrEqual(2);
          expect(Math.abs(c.textOffset), c.id).toBeLessThanOrEqual(1);
          icons.push(c.iconTop);
          labels.push(c.textCenter);
        }
        captions.push(...m.groupLabelBottoms);
        for (const stack of m.switchStacks) {
          expect(Math.min(stack.top, stack.bottom), `${tab} switch hit areas`).toBeGreaterThanOrEqual(-0.5);
        }
      }
      for (const row of [icons, labels, captions]) {
        expect(Math.max(...row) - Math.min(...row), 'aligned across tabs').toBeLessThanOrEqual(1);
      }
      await page.evaluate(() => document.documentElement.style.removeProperty('font-size'));
      await expect.poll(async () => (await id('top-bar').boundingBox())!.height).toBe(initial);
    });
  });
}

test.describe('focus in the touch ribbon', () => {
  test.use({ hasTouch: true });

  test('Tab and Shift+Tab reveal whole command labels through both ends of a scrolling ribbon', async ({ page }) => {
    await openTutorial(page, { width: 641, height: 768 });
    await page.evaluate(async () => {
      await document.fonts.ready;
      document.documentElement.style.fontSize = '17.5px';
    });
    const panel = page.getByTestId('ribbon-panel-print');
    await page.getByTestId('ribbon-tab-print').tap();
    await expect(panel).toBeVisible();
    await settleRibbon(page);
    const commands = await panel.locator('button').filter({
      has: page.locator('[data-q-slot="ribbon-label"]'),
    }).all();
    await expect(panel.locator('[data-q-slot="ribbon-scroll-next"]')).toBeVisible();
    const [paper, signatures, ...rest] = commands;
    await expect(paper).toHaveAttribute('data-testid', 'ribbon-impose-page-paper');
    await expect(signatures).toHaveAttribute('data-testid', 'ribbon-signatures-map');
    const checkedSegment = (id: string) => panel.getByTestId(id).locator('[aria-checked="true"]');
    const stops = [
      paper,
      panel.getByTestId('select-sheet-preset'),
      checkedSegment('sheet-orientation-control'),
      panel.getByTestId('select-impose-format'),
      panel.getByTestId('select-duplex-mode'),
      checkedSegment('select-flip-edge'),
      panel.getByTestId('ribbon-printer-options'),
      signatures,
      ...rest,
    ];
    await paper.focus();
    for (const key of ['Tab', 'Shift+Tab']) {
      for (const stop of stops.slice(1)) {
        await page.keyboard.press(key);
        await expect(stop).toBeFocused();
        if (commands.includes(stop)) {
          await expect(stop.locator('[data-q-slot="ribbon-label"]')).toBeInViewport({ ratio: 1 });
        }
        if (stop === signatures && key === 'Tab') {
          await page.keyboard.press('Enter');
          await expect(page.getByTestId('signatures-dialog')).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(signatures).toBeFocused();
        }
      }
      stops.reverse();
    }
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
  });

  test('a touch tablet scrolls a custom sheet with the longest Portuguese fold name clear of pinned output', async ({ page }) => {
    const catalog = CATALOGS['pt-BR'];
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'pt-BR'));
    await openTutorial(page, { width: 1024, height: 768 });
    const panel = page.getByTestId('ribbon-panel-print');
    await page.getByTestId('ribbon-tab-print').tap();
    await panel.getByTestId('select-sheet-preset').tap();
    await page.getByRole('option', { name: catalog['common.customMm'] }).tap();
    await expect(panel.getByTestId('input-sheet-height')).toBeVisible();
    const fold = panel.getByTestId('select-impose-format');
    await fold.tap();
    await page.getByRole('option', { name: catalog['impose.formatSextodecimoShort'] }).tap();
    await expect(fold).toContainText(catalog['impose.formatSextodecimoShort']);
    await settleRibbon(page);

    const track = panel.locator('[data-q-slot="ribbon-track"]');
    const output = panel.getByTestId('ribbon-impose-download');
    for (const id of ['input-sheet-width', 'input-sheet-height']) {
      const field = panel.locator('[data-q-slot="number-input"]').filter({ has: page.getByTestId(id) });
      await expect(field).toBeInViewport({ ratio: 1 });
    }
    await expect(fold).toBeInViewport({ ratio: 1 });
    await expect(output).toBeInViewport({ ratio: 1 });
    await expectCleanBars(page, 'Portuguese touch sheet');
    await panel.locator('[data-q-slot="ribbon-scroll-next"]').tap();
    await settledRibbon(track);
    await expect(panel.getByTestId('ribbon-impose-options')).toBeInViewport({ ratio: 1 });
    await expect(output).toBeInViewport({ ratio: 1 });
    await expectCleanBars(page, 'Portuguese touch binding');
    await panel.locator('[data-q-slot="ribbon-scroll-prev"]').tap();
    await expect.poll(() => track.evaluate((el) => el.scrollLeft)).toBe(0);
    await expect(panel.getByTestId('ribbon-impose-page-paper')).toBeInViewport({ ratio: 1 });
  });

  test('a tablet opens Page & Paper from a full command and Printer & duplex from a 36x24 launcher, and the Print ribbon fits', async ({ page }) => {
    await openTutorial(page, { width: 1024, height: 768 });
    await page.getByTestId('ribbon-tab-print').tap();
    await settleRibbon(page);
    for (const custom of [false, true]) {
      if (custom) {
        await page.getByTestId('select-sheet-preset').tap();
        await page.getByRole('option', { name: 'Custom (mm)' }).tap();
        await expect(page.getByTestId('input-sheet-width')).toBeVisible();
      }
      for (const [control, width, height] of [
        ['ribbon-impose-page-paper', 44, 44],
        ['ribbon-printer-options', 36, 24],
      ] as const) {
        const box = (await page.getByTestId(control).boundingBox())!;
        expect(box.width, `${control}, custom ${custom}: width`).toBeGreaterThanOrEqual(width);
        expect(box.height, `${control}, custom ${custom}: height`).toBeGreaterThanOrEqual(height);
      }
      expect((await measureTab(page, 'print')).overflow, `custom ${custom}: track`).toBe(0);
      await expectCleanBars(page, `touch impose, custom ${custom}`);
    }
    await page.getByTestId('ribbon-impose-page-paper').tap();
    await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
    await page.getByTestId('page-paper-close').tap();
    await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
    // The Printer launcher opens Impose Options on the section it is named for.
    await page.getByTestId('ribbon-printer-options').tap();
    const options = page.getByTestId('impose-options-dialog');
    await expect(options).toBeVisible();
    await expect(options.getByTestId('options-section-duplex')).toHaveAttribute('aria-selected', 'true');
    await expect(options.getByTestId('select-duplex-mode-dialog')).toBeVisible();
  });

  test('tapping a number field at the track edge leaves its caret under the pointer', async ({ page }) => {
    await openTutorial(page, { width: 880, height: 768 });
    await page.getByTestId('ribbon-tab-design').tap();
    const field = page.getByTestId('input-font-size');
    await field.evaluate(el => el.scrollIntoView({ block: 'nearest', inline: 'end' }));
    await settleRibbon(page);
    const box = (await field.boundingBox())!;
    await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
    await expect(field).toBeFocused();
    await settleRibbon(page);
    expect((await field.boundingBox())!.x).toBe(box.x);
  });

  test('a switch at the edge of the track stays under the pointer for a second tap', async ({ page }) => {
    await openTutorial(page, { width: 880, height: 768 });
    await page.getByTestId('ribbon-tab-design').tap();
    const toggle = page.getByTestId('switch-justify');
    await toggle.evaluate((el) => el.scrollIntoView({ block: 'nearest', inline: 'end' }));
    await settleRibbon(page);
    const initial = await toggle.getAttribute('aria-checked');
    const box = (await toggle.boundingBox())!;
    for (const checked of [initial !== 'true', initial === 'true']) {
      await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
      await expect(toggle).toHaveAttribute('aria-checked', String(checked));
      await settleRibbon(page);
      expect(Math.abs((await toggle.boundingBox())!.x - box.x)).toBeLessThanOrEqual(1);
    }
  });

  test('moving output into and out of the track preserves focus and the current field draft', async ({ page }) => {
    const id = (key: string) => page.getByTestId(key);
    const wide = { width: 1366, height: 768 };
    const narrow = { width: 480, height: 415 };
    await openTutorial(page, wide);
    await page.evaluate(() => { document.documentElement.style.fontSize = '20px'; });
    const inTrack = page.locator('[data-q-slot="ribbon-track"] [data-q-pinned]');
    const resizeWithFocus = async (control: Locator, box = control) => {
      for (const viewport of [narrow, wide]) {
        await page.setViewportSize(viewport);
        await expect(inTrack).toHaveCount(viewport === narrow ? 1 : 0);
        await expect(control).toBeFocused();
        await expect(box).toBeInViewport({ ratio: 0.99 });
      }
    };

    await id('ribbon-tab-print').tap();
    await id('ribbon-impose-view').focus();
    await page.keyboard.press('Tab');
    await expect(id('ribbon-impose-download')).toBeFocused();
    await resizeWithFocus(id('ribbon-impose-download'));

    await id('ribbon-tab-design').tap();
    const field = id('input-font-size');
    await field.fill('11.25');
    await resizeWithFocus(field, page.locator('[data-q-slot="number-input"]').filter({ has: field }));
    await expect(field).toHaveValue('11.25');
  });
});

// auditLayout does not list a ribbon that scrolls by its own arrows, so desktop fit is held here:
// at 1366 no tab scrolls, in any locale.
for (const locale of ALL_LOCALES) {
  test.describe(`desktop ribbon at 1366px in ${locale}`, () => {
    test.use({ locale });

    test('every tab fits its commands without scrolling', async ({ page }) => {
      await openTutorial(page, { width: 1366, height: 768 });
      for (const tab of TABS) {
        await page.getByTestId(`ribbon-tab-${tab}`).click();
        const panel = page.getByTestId(`ribbon-panel-${tab}`);
        await expect(panel).toBeVisible();
        const { commands, btnW } = await measureTab(page, tab);
        for (const command of commands) {
          expect(command.width, `${locale} ${command.id}: standard width`).toBe(btnW);
          expect(command.lines, `${locale} ${command.id}: label height`).toBeLessThanOrEqual(2);
          expect(Math.abs(command.textOffset), `${locale} ${command.id}: centred text`).toBeLessThanOrEqual(1);
        }
        const overflow = await panel
          .locator('[data-q-slot="ribbon-track"]')
          .evaluate((track) => track.scrollWidth - track.clientWidth);
        expect(overflow, `${locale} ${tab}: no horizontal scroll`).toBeLessThanOrEqual(0);
        await expect(panel.locator('[data-q-slot="ribbon-scroll-next"]'), `${locale} ${tab}: no scroll arrow`).toHaveCount(0);
      }
    });
  });
}

// For imported PDFs, the Design tab is disabled. Print must still offer Page & Paper,
// even with the longest fold name and a custom sheet's fields.
for (const locale of ALL_LOCALES) {
  test.describe(`Print ribbon in ${locale}`, () => {
    test.use({ locale });

    test('leads with Page & Paper and fits every command, for a manuscript and for a PDF', async ({ page }) => {
      const id = (key: string) => page.getByTestId(key);
      const cat = CATALOGS[locale];
      const arrows = id('ribbon-panel-print').locator('[data-q-slot^="ribbon-scroll-"]');
      for (const source of ['manuscript', 'pdf'] as const) {
        const title = `Ribbon fit, ${source}`;
        await openStudio(page, { width: 1366, height: 768 });
        if (source === 'pdf') {
          await importPdfFromWelcome(page, 'book.pdf', buildSamplePdf({ pages: 16, title }), title);
          await expect(id('ribbon-tab-design')).toBeDisabled();
        } else {
          await importEpubFromWelcome(page, 'book.epub', buildSampleEpub({ title, chapters: 1 }), title);
        }
        await openTab(page, 'print');
        const expectFit = async (sheet: string) => {
          for (const width of [1366, 1024]) {
            await page.setViewportSize({ width, height: 768 });
            await settleRibbon(page);
            const where = `${locale} ${source} ${sheet} at ${width}px`;
            const { commands, overflow } = await measureTab(page, 'print');
            expect(commands[0].id, `${where}: first command`).toBe('ribbon-impose-page-paper');
            for (const command of commands) {
              expect(command.clipped, `${where} ${command.id}: label not clipped`).toBe(false);
              expect(command.lines, `${where} ${command.id}: label within two lines`).toBeLessThanOrEqual(2);
            }
            expect(overflow, `${where}: no horizontal scroll`).toBeLessThanOrEqual(0);
            await expect(arrows, `${where}: no scroll arrows`).toHaveCount(0);
            await expectCleanBars(page, where);
          }
        };
        await expectFit('A4');
        await expectCustomSheetRow(page, cat['common.customMm']);
        await expectFit('custom');
        await id('select-impose-format').click();
        await page.getByRole('option', { name: cat['impose.formatSextodecimoShort'] }).click();
        await expect(id('select-impose-format')).toContainText(cat['impose.formatSextodecimoShort']);
        await expectFit('custom sextodecimo');

        await id('ribbon-impose-page-paper').click();
        await expect(id('page-paper-dialog')).toBeVisible();
        await expect(id('ribbon-tab-print')).toHaveAttribute('aria-selected', 'true');
        await id('page-paper-close').click();
        await expect(id('page-paper-dialog')).toBeHidden();
      }
    });
  });
}

/** The Manuscript ribbon's groups by their commands: book-wide commands only, two or more a group. */
const MANUSCRIPT_GROUPS = [
  ['ribbon-split-books', 'ribbon-exclude-boilerplate'],
  ['ribbon-split-chapters', 'ribbon-organize'],
  ['ribbon-find-replace', 'ribbon-smart-typography', 'ribbon-review-words', 'ribbon-open-images'],
];

for (const locale of ALL_LOCALES) {
  test.describe(`Manuscript ribbon in ${locale}`, () => {
    test.use({ locale });

    test('keeps its book-wide groups whole and unobstructed on desktop and the phone sheet', async ({
      page,
      runtimeErrors,
    }) => {
      // Local Native answers the bad pattern with HTTP 400, which Chrome logs.
      runtimeErrors.allow(/status of 400 \(Bad Request\) \(\S+\/api\/replace-text\)$/);
      await openTutorial(page, { width: 1366, height: 768 });
      const sheet = page.getByTestId('phone-ribbon-sheet');
      for (const viewport of [
        { width: 1920, height: 1080 },
        { width: 1366, height: 768 },
        { width: 1024, height: 768 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(viewport);
        const phone = viewport.width === 390;
        await page.getByTestId('ribbon-tab-manuscript').click();
        if (phone) await expect(sheet).toBeVisible();
        const panel = page.getByTestId('ribbon-panel-manuscript');
        await expect(panel).toBeVisible();
        await settleRibbon(page);
        const where = `${locale} ${viewport.width}px`;
        // The phone sheet stacks the same groups as sections.
        const groups = await panel
          .locator('[data-q-slot="ribbon-group"], [data-q-slot="sheet-group"]')
          .evaluateAll((els) =>
            els.map((group) =>
              [...group.querySelectorAll<HTMLElement>('[data-q-slot="button"][data-testid]')].map((b) => b.dataset.testid),
            ),
          );
        expect(groups, `${where}: groups and their commands`).toEqual(
          MANUSCRIPT_GROUPS.map((group, index) => index === 2 && !phone
            ? ['ribbon-find-prev', 'ribbon-find-next', group[0], 'ribbon-find-options', ...group.slice(1)] : group),
        );
        await expectCleanBars(page, where);
        if (phone) {
          await page.keyboard.press('Escape');
          await expect(sheet).toBeHidden();
          continue;
        }
        const { commands, thinGroups, overflow } = await measureTab(page, 'manuscript');
        expect(thinGroups, `${where}: groups with fewer than two controls`).toEqual([]);
        for (const command of commands) {
          expect(command.clipped, `${where} ${command.id}: label not clipped`).toBe(false);
          expect(command.lines, `${where} ${command.id}: label within two lines`).toBeLessThanOrEqual(2);
        }
        const find = page.getByTestId('ribbon-find');
        const options = page.getByTestId('ribbon-find-options');
        const prev = page.getByTestId('ribbon-find-prev');
        const count = page.getByTestId('ribbon-find-count');
        const next = page.getByTestId('ribbon-find-next');
        const replace = page.getByTestId('ribbon-find-replace');
        const restingPrev = (await prev.boundingBox())!;
        const restingReplace = (await replace.boundingBox())!;
        const restingOptions = (await options.boundingBox())!;
        await find.fill('the');
        await expect(next).toBeEnabled();
        // `< 1 of N >` stays compactly grouped on the left while Replace and Aa.* stay pinned right.
        expect(await prev.boundingBox(), `${where}: prev stays put`).toEqual(restingPrev);
        expect(await replace.boundingBox(), `${where}: replace stays put`).toEqual(restingReplace);
        expect(await options.boundingBox(), `${where}: options stays put`).toEqual(restingOptions);
        const countBox = (await count.boundingBox())!;
        const nextBox = (await next.boundingBox())!;
        expect(countBox.x, `${where}: count sits right after prev`).toBeGreaterThanOrEqual(restingPrev.x + restingPrev.width);
        expect(nextBox.x - (countBox.x + countBox.width), `${where}: next hugs count tightly`).toBeLessThanOrEqual(8);
        expect(nextBox.x + nextBox.width, `${where}: stepper stays left of replace`).toBeLessThan(restingReplace.x);
        await expectCleanBars(page, where);
        await options.click();
        await expect(page.getByTestId('ribbon-find-reset-options')).toBeVisible();
        await settleRibbon(page);
        await expectCleanBars(page, where);
        await page.getByRole('checkbox', { name: CATALOGS[locale]['edit.regex'], exact: true }).click();
        await page.keyboard.press('Escape');
        await expect(options).toBeFocused();
        await expect(find).toHaveValue('the');
        // A pattern cut short names its fault, whole, in the stepper's place. Nothing else moves.
        const resting = await panel.boundingBox();
        await find.fill('(');
        await expect(count).toHaveText(CATALOGS[locale]['edit.patternFault']);
        expect(await count.evaluate((el) => el.scrollWidth - el.clientWidth), `${where}: fault cut`).toBeLessThanOrEqual(0);
        expect(await panel.boundingBox(), `${where}: ribbon keeps its size`).toEqual(resting);
        expect(await replace.boundingBox(), `${where}: replace stays put`).toEqual(restingReplace);
        expect(await options.boundingBox(), `${where}: options stays put`).toEqual(restingOptions);
        await expectCleanBars(page, where);
        await options.click();
        await page.getByTestId('ribbon-find-reset-options').click();
        await page.keyboard.press('Escape');
        await expect(options).toBeFocused();
        await page.getByTestId('ribbon-find-clear').click();
        await expect(find).toBeFocused();
        await expect(find).toHaveValue('');
        expect(overflow, `${where}: no horizontal scroll`).toBeLessThanOrEqual(0);
        await expect(panel.locator('[data-q-slot^="ribbon-scroll-"]'), `${where}: no scroll arrows`).toHaveCount(0);
      }
    });
  });
}

for (const locale of ['pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`compact header at 1024px in ${locale}`, () => {
    test.use({ locale });

    test('header and ribbon controls never overlap, and dialog labels stay in their column', async ({ page }) => {
      const viewport = { width: 1024, height: 768 };
      await openTutorial(page, viewport);
      for (const tab of TABS) {
        await page.getByTestId(`ribbon-tab-${tab}`).click();
        await expectCleanBars(page, tab);
        if (tab === 'file') {
          await settleRibbon(page);
          const { overflow, commands } = await measureTab(page, tab);
          expect(overflow, 'File fits the compact ribbon').toBe(0);
          for (const command of commands) {
            expect(command.clipped, command.id).toBe(false);
            expect(command.lines, command.id).toBeLessThanOrEqual(2);
          }
        }
      }
      const redo = (await page.getByTestId('btn-redo').boundingBox())!;
      const firstTab = (await page.getByTestId('ribbon-tab-file').boundingBox())!;
      expect(firstTab.x, 'redo stays clear of the first ribbon tab').toBeGreaterThanOrEqual(redo.x + redo.width);
      const title = (await page.getByTestId('project-title').boundingBox())!;
      expect(title.width, 'book title stays legible').toBeGreaterThanOrEqual(80);

      await openTab(page, 'print');
      const cat = CATALOGS[locale];
      // The longest labels: the custom sheet keeps one field height, and the Print ribbon fits
      // without scrolling, its last track command on screen.
      if (locale === 'de' || locale === 'fr' || locale === 'es') {
        await expectCustomSheetRow(page, cat['common.customMm']);
        await expectCleanBars(page, 'impose with a custom sheet');
        const track = page.getByTestId('ribbon-panel-print').locator('[data-q-slot="ribbon-track"]');
        expect(
          await track.evaluate((el) => el.scrollWidth - el.clientWidth),
          'impose ribbon with a custom sheet scrolls',
        ).toBeLessThanOrEqual(0);
        await expect(page.getByTestId('ribbon-signatures-map')).toBeInViewport({ ratio: 1 });
      }
      // Page & Paper leads the Sheet group, and is named by its label without the line break.
      const pagePaper = page.getByTestId('ribbon-impose-page-paper');
      await expect(pagePaper).toBeInViewport({ ratio: 1 });
      await expect(pagePaper).toHaveAccessibleName(cat['typeset.pagePaper']);
      await pagePaper.click();
      const paper = page.getByTestId('page-paper-dialog');
      await expect(paper).toBeVisible();
      expect((await auditLayout(page)).clippedControls, 'page & paper: clipped controls').toEqual([]);
      // A segmented control scrolls instead of clipping, so the audit cannot see it overflow.
      const orientation = paper.getByTestId('sheet-orientation-control-dialog');
      await expect
        .poll(() => orientation.evaluate((el) => el.scrollWidth - el.clientWidth), 'orientation pair fits its field')
        .toBeLessThanOrEqual(0);
      await page.getByTestId('page-paper-close').click();
      await expect(paper).toBeHidden();
      await page.getByTestId('ribbon-impose-options').click();
      const dialog = page.getByTestId('impose-options-dialog');
      await expect(dialog).toBeVisible();
      expect((await auditLayout(page)).clippedControls, 'impose options: clipped controls').toEqual([]);
      await page.getByTestId('impose-options-close').click();
      await expect(dialog).toBeHidden();
      await page.getByTestId('ribbon-signatures-map').click();
      const signatures = page.getByTestId('signatures-dialog');
      await expect(signatures).toBeVisible();
      expect((await auditLayout(page)).clippedControls, 'signatures: clipped controls').toEqual([]);
      await showSignaturesView(page, 'map');
      expect((await auditLayout(page)).clippedControls, 'signatures map: clipped controls').toEqual([]);
      // The longest labels wrap in the label column and never reach their field.
      await openOptionsSection(page, 'gatherings', 'signatures-dialog');
      for (const [key, input] of [
        ['impose.customSigs', 'input-custom-signatures'],
        ['impose.pageRange', 'input-page-range'],
      ] as const) {
        const label = (await signatures.getByText(cat[key], { exact: true }).boundingBox())!;
        const field = (await signatures.getByTestId(input).boundingBox())!;
        expect(label.x + label.width, `${key} label stays in its column`).toBeLessThanOrEqual(field.x);
      }
    });
  });
}

for (const locale of ALL_LOCALES) {
  test.describe(`two-row header at 760px in ${locale}`, () => {
    test.use({ locale });

    test('every header and ribbon control is reachable, and an overflowing ribbon scrolls by its buttons', async ({
      page,
    }) => {
      const viewport = { width: 760, height: 700 };
      await openTutorial(page, viewport);
      for (const id of ['btn-undo', 'toggle-left-pane', 'btn-settings', ...TABS.map((tab) => `ribbon-tab-${tab}`)]) {
        // A trial hover runs the pointer hit test without acting, so disabled Undo is checked too.
        await page.getByTestId(id).hover({ trial: true });
      }
      for (const tab of TABS) {
        await page.getByTestId(`ribbon-tab-${tab}`).click();
        await expectCleanBars(page, tab);
        const pinned = await pinnedClearOfTrack(page, tab);
        if (pinned) {
          expect(pinned.right, `${tab}: output group on screen`).toBeLessThanOrEqual(viewport.width);
          expect(pinned.gap, `${tab}: output group clear of the track`).toBeGreaterThanOrEqual(0);
        }
      }

      await openTab(page, 'design');
      const panel = page.getByTestId('ribbon-panel-design');
      const track = panel.locator('[data-q-slot="ribbon-track"]');
      const next = panel.locator('[data-q-slot="ribbon-scroll-next"]');
      const prev = panel.locator('[data-q-slot="ribbon-scroll-prev"]');
      await expect(next).toBeVisible();
      await expect(next).toHaveAttribute('aria-label', CATALOGS[locale]['ribbon.scrollRight']);
      await expect(prev).toHaveCount(0);
      const lastCommand = panel.getByTestId('btn-more-typeset-options');
      const inTrack = () =>
        lastCommand.evaluate((el) => {
          const t = el.closest('[data-q-slot="ribbon-track"]')!.getBoundingClientRect();
          const r = el.getBoundingClientRect();
          // Integer scrollWidth and clientWidth round independently at DPR 1, so the clamped max scrollLeft can sit up to 1px shy of fractional edges.
          return r.left >= t.left - 1 && r.right <= t.right + 1;
        });
      expect(await inTrack(), 'last command starts hidden').toBe(false);
      const settle = () => settledRibbon(track);
      await next.click();
      await settle();
      await expect(prev).toBeVisible();
      expect(await track.evaluate((el) => el.scrollLeft)).toBeGreaterThan(0);
      while (await next.isVisible()) {
        await next.click();
        await settle();
      }
      await expect.poll(inTrack, 'last command scrolled into view').toBe(true);
      await expectCleanBars(page, 'typeset scrolled to the end');
    });
  });
}

test('search frames the whole ribbon field and centers its label clear of other commands', async ({ page }) => {
  await openTutorial(page, { width: 1366, height: 768 });
  await page.getByTestId('ribbon-collapse').click();
  for (const [query, target] of [
    ['line spacing', 'input-leading'],
    ['font size', 'input-font-size'],
    ['indent', 'input-indent'],
  ]) {
    await page.keyboard.press('Control+k');
    const search = page.getByTestId('command-palette-input');
    await search.fill(query);
    await search.press('Enter');
    const control = page.getByTestId(target);
    await expect(control).toBeFocused();
    await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
    await expect.poll(() => control.evaluate((el) => {
      const field = el.closest('[data-q-slot="number-input"]')!.getBoundingClientRect();
      const ribbon = el.closest('[data-q-slot="ribbon-toolbar"]')!.getBoundingClientRect();
      const frame = document.querySelector('[data-testid="spotlight-beacon"] > div')!.getBoundingClientRect();
      const tag = document.querySelector('[data-testid="spotlight-beacon"] > span')!.getBoundingClientRect();
      return frame.left <= field.left && frame.right >= field.right && tag.top >= ribbon.bottom &&
        Math.abs((tag.left + tag.width / 2) - (field.left + field.width / 2)) <= 1;
    }), query).toBe(true);
    await page.keyboard.press('Tab');
  }
});

test.describe('sheet orientation pair', () => {
  const viewport = { width: 1366, height: 768 };
  const sheetSelect = (page: Page) => page.getByTestId('select-sheet-preset');

  test('ribbon and dialog show one orientation, and picking the shown one changes nothing', async ({ page }) => {
    await openTutorial(page, viewport);
    await openTab(page, 'print');
    await expect(sheetSelect(page)).toContainText('297 × 210 mm');
    await expect(page.getByTestId('sheet-orientation-landscape')).toHaveAttribute('aria-checked', 'true');

    // Picking the option already shown writes nothing.
    await page.getByTestId('sheet-orientation-landscape').click();
    await expect(sheetSelect(page)).toContainText('297 × 210 mm');
    await expect(page.getByTestId('sheet-orientation-portrait')).toHaveAttribute('aria-checked', 'false');

    await page.getByTestId('sheet-orientation-portrait').click();
    await expect(sheetSelect(page)).toContainText('210 × 297 mm');

    // The dialog is modal, so the ribbon is checked again once it closes.
    await page.getByTestId('ribbon-impose-page-paper').click();
    const dialog = page.getByTestId('page-paper-dialog');
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('sheet-orientation-portrait-dialog')).toHaveAttribute('aria-checked', 'true');
    await page.getByTestId('sheet-orientation-landscape-dialog').click();
    await expect(page.getByTestId('sheet-orientation-landscape-dialog')).toHaveAttribute('aria-checked', 'true');
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.getByTestId('sheet-orientation-landscape')).toHaveAttribute('aria-checked', 'true');
    await expect(sheetSelect(page)).toContainText('297 × 210 mm');
  });

  test('quick clicks settle on the last orientation picked', async ({ page }) => {
    await openTutorial(page, viewport);
    await openTab(page, 'print');
    await page.getByTestId('sheet-orientation-portrait').click();
    await page.getByTestId('sheet-orientation-landscape').click();
    await page.getByTestId('sheet-orientation-portrait').click();
    await expect(page.getByTestId('sheet-orientation-portrait')).toHaveAttribute('aria-checked', 'true');
    await expect(sheetSelect(page)).toContainText('210 × 297 mm');
  });

  test('a typed custom width is kept when the orientation changes at once', async ({ page }) => {
    await openTutorial(page, viewport);
    await openTab(page, 'print');
    await sheetSelect(page).click();
    await page.getByRole('option', { name: 'Custom (mm)' }).click();
    const width = page.getByTestId('input-sheet-width');
    const height = page.getByTestId('input-sheet-height');
    await width.fill('300');
    await page.getByTestId('sheet-orientation-portrait').click();
    await expect(width).toHaveValue('210');
    await expect(height).toHaveValue('300');
    await expect(page.getByTestId('sheet-orientation-portrait')).toHaveAttribute('aria-checked', 'true');
  });

  test('a fractional sheet stays editable in both controls until a preset is selected', async ({ page }) => {
    await openTutorial(page, viewport);
    await openTab(page, 'print');
    await sheetSelect(page).click();
    await page.getByRole('option', { name: 'Custom (mm)' }).click();
    const width = page.getByTestId('input-sheet-width');
    await width.fill('297.4');
    await width.press('Enter');
    await expect(width).toHaveValue('297.4');

    await page.getByTestId('ribbon-impose-page-paper').click();
    await expect(page.getByTestId('input-sheet-width-dialog')).toHaveValue('297.4');
    const height = page.getByTestId('input-sheet-height-dialog');
    await height.fill('209.8');
    await height.press('Enter');
    await expect(height).toHaveValue('209.8');
    await page.getByTestId('page-paper-close').click();
    await expect(page.getByTestId('input-sheet-height')).toHaveValue('209.8');
    const download = await downloadCalibrationSheet(page);
    expect(download.suggestedFilename()).toBe('quire-calibration-297.4x209.8mm.pdf');

    await page.getByTestId('ribbon-impose-page-paper').click();
    await page.getByTestId('select-sheet-preset-dialog').click();
    await page.getByRole('option', { name: /^A4 / }).click();
    await page.getByTestId('page-paper-close').click();
    await expect(sheetSelect(page)).toContainText('297 × 210 mm');
    await expect(width).toBeHidden();
  });
});

for (const locale of ALL_LOCALES) {
  test.describe(`compact header with a long title in ${locale}`, () => {
    test.use({ locale });

    test('the book title yields space without pushing controls under tabs or off screen', async ({ page }) => {
      await openStudio(page, { width: 1024, height: 768 });
      const title = 'The Palatine Press and its illustrations in the nineteenth century';
      await page.getByTestId('input-import-file').setInputFiles({
        name: `${title}.md`,
        mimeType: 'text/markdown',
        buffer: Buffer.from('# Paper and thread\n\nA gathering of folded sheets.'),
      });
      await expect(page.getByTestId('project-title')).toHaveText(title);
      await page.evaluate(() => document.fonts.ready);
      for (const width of [1024, 961, 1201, 1366]) {
        await page.setViewportSize({ width, height: 768 });
        await expect.poll(() => page.getByTestId('top-bar').evaluate((bar) => {
          const box = (id: string) => bar.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
          return {
            titleLegible: box('project-title').width >= 80,
            tabsClear: box('btn-redo').right <= box('ribbon-tab-file').left,
            controlsFit: bar.scrollWidth <= bar.clientWidth,
          };
        }), { message: `${locale} header at ${width}px` }).toEqual({
          titleLegible: true, tabsClear: true, controlsFit: true,
        });
        const positions: number[] = [];
        for (const tab of ['design', 'manuscript', 'print']) {
          await page.getByTestId(`ribbon-tab-${tab}`).click();
          await expect(page.getByTestId(`ribbon-panel-${tab}`)).toBeVisible();
          positions.push((await page.getByTestId('ribbon-tab-file').boundingBox())!.x);
        }
        expect(Math.max(...positions) - Math.min(...positions), `${locale} tab movement at ${width}px`).toBeLessThanOrEqual(0.5);
      }
    });
  });
}

for (const locale of ['de', 'fr']) {
  test.describe(`narrow phone header in ${locale}`, () => {
    test.use({ locale, hasTouch: true });

    test('every active workflow label fits beside the view switch without shrinking touch targets', async ({ page }) => {
      await openTutorial(page, { width: 320, height: 680 });
      const bar = page.getByTestId('top-bar');
      const sheet = page.getByTestId('phone-ribbon-sheet');
      for (const tab of TABS) {
        const button = page.getByTestId(`ribbon-tab-${tab}`);
        await button.tap();
        await expect(sheet).toBeVisible();
        await expect(button).toHaveAttribute('aria-selected', 'true');
        const fits = await bar.evaluate((header) => {
          const tabs = header.querySelector('[data-q-slot="tabs-list"]')!;
          const targets = header.querySelectorAll('[role="tab"], [data-q-slot="segmented-item"]');
          return tabs.scrollWidth <= tabs.clientWidth && [...targets].every((target) => {
            const box = target.getBoundingClientRect();
            return box.width >= (target.getAttribute('role') === 'tab' ? 32 : 30) && box.height >= 32;
          });
        });
        expect(fits, `${locale} header with ${tab} selected`).toBe(true);
        await page.keyboard.press('Escape');
        await expect(sheet).toBeHidden();
      }
    });
  });
}

test('phone ribbon footers centre paired commands and keep a single command inline', async ({ page }) => {
  await openTutorial(page, { width: 320, height: 680 });
  const sheet = page.getByTestId('phone-ribbon-sheet');
  const actions = sheet.locator('[data-q-sheet-footer-actions] > button');
  for (const [tab, count] of [['design', 1], ['print', 2]] as const) {
    await page.getByTestId(`ribbon-tab-${tab}`).click();
    await expect(actions).toHaveCount(count);
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 680 });
      expect((await auditLayout(page)).offCentreControls).toEqual([]);
      const commands = await actions.evaluateAll((buttons) => buttons.map((button) => {
        const box = button.getBoundingClientRect();
        const icon = button.firstElementChild!.getBoundingClientRect();
        const label = button.lastElementChild!.getBoundingClientRect();
        return {
          height: box.height,
          inline: icon.right <= label.left,
          iconOffset: Math.abs(icon.left + icon.width / 2 - box.left - box.width / 2),
        };
      }));
      for (const command of commands) {
        expect(command.height).toBeGreaterThanOrEqual(44);
        expect(command.height).toBe(commands[0].height);
        if (count === 1) expect(command.inline).toBe(true);
        else expect(command.iconOffset).toBeLessThanOrEqual(1);
      }
    }
    if (count === 2) {
      // Keep the wrap exercise independent of future translations.
      await actions.first().evaluate((button) => {
        const label = button.lastElementChild!;
        label.textContent = [label.textContent, label.textContent, label.textContent].join(' ');
      });
      const audit = await auditLayout(page);
      expect(audit.offCentreControls).toEqual([]);
      expect(audit.clippedControls).toEqual([]);
    }
    await page.keyboard.press('Escape');
    await expect(sheet).toBeHidden();
  }
});

test('view labels fit without adding a header row when crossing the phone breakpoint', async ({ page }) => {
  await openTutorial(page, { width: 760, height: 768 });
  await page.evaluate(() => document.fonts.ready);
  const errors = await page.evaluateHandle(() => {
    const messages: string[] = [];
    window.addEventListener('error', (event) => messages.push(event.message));
    return messages;
  });
  const labels = page.getByTestId('canvas-view-switch').locator('[data-q-slot="segmented-label"]:visible');
  for (const width of [390, 641, 760, 641, 390]) {
    await page.setViewportSize({ width, height: 768 });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    if (width === 390) {
      await expect(labels).toHaveCount(0);
    } else {
      const redo = (await page.getByTestId('btn-redo').boundingBox())!;
      const settings = (await page.getByTestId('btn-settings').boundingBox())!;
      expect(Math.abs(settings.y - redo.y), `settings stay on the first row at ${width}px`).toBeLessThan(redo.height);
      if (width === 760) await expect(labels).toHaveCount(3);
    }
  }
  expect(await errors.jsonValue()).toEqual([]);
});

test('returning to a fitting width releases the ribbon scroll buttons', async ({ page }) => {
  // File is the compact tab that fits at 1024px and scrolls at 680px. Manuscript still fits at
  // 680px, so it has no arrows to release there.
  await openTutorial(page, { width: 1024, height: 768 });
  await page.getByTestId('ribbon-tab-file').click();
  const panel = page.getByTestId('ribbon-panel-file');
  const arrows = panel.locator('[data-q-slot^="ribbon-scroll-"]');
  const track = panel.locator('[data-q-slot="ribbon-track"]');
  await expect(arrows).toHaveCount(0);
  const slack = await panel.evaluate((el) => {
    const row = el.querySelector('[data-q-slot="ribbon-track"]')!;
    return el.clientWidth - row.scrollWidth;
  });
  await page.setViewportSize({ width: 680, height: 768 });
  await expect(panel.locator('[data-q-slot="ribbon-scroll-next"]')).toBeVisible();
  // Back to a width the track only just fits: the arrows go even with little room to spare.
  await page.setViewportSize({ width: Math.min(1024, 1024 - slack + 17), height: 768 });
  await expect(arrows).toHaveCount(0);
  expect(await track.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
});

/**
 * Makes every label in the open ribbon tab about 40% longer, all of it in its longest word. The font
 * name stays: it is the reader's own data, of any length, and ends in an ellipsis.
 */
function lengthenRibbonLabels(page: Page, tab: string) {
  return page.getByTestId(`ribbon-panel-${tab}`).evaluate((panel) => {
    const walker = document.createTreeWalker(panel, NodeFilter.SHOW_TEXT);
    const nodes: Text[] = [];
    while (walker.nextNode()) {
      const node = walker.currentNode as Text;
      if (!/\p{L}{2}/u.test(node.data)) continue;
      if (!node.parentElement!.closest('[data-testid="select-font-family"]')) nodes.push(node);
    }
    for (const node of nodes) {
      const word = node.data.split(/\s+/).sort((a, b) => b.length - a.length)[0];
      const extra = 'enunge'.repeat(10).slice(0, Math.ceil(node.data.trim().length * 0.4));
      node.data = node.data.replace(word, word + extra);
    }
    return nodes.length;
  });
}

/** What the open ribbon tab shows now: controls wholly in view, text outside its box, and controls that overlap. */
function inspectRibbon(page: Page, tab: string) {
  return page.getByTestId(`ribbon-panel-${tab}`).evaluate((panel) => {
    const selector =
      '[data-q-slot="input-field"], [data-q-slot="button"], [data-q-slot="select"], [data-q-slot="number-input"], [data-q-slot="switch"], [data-q-slot="segmented-control"]';
    const controls = [...panel.querySelectorAll<HTMLElement>(`[data-q-slot="ribbon-group"] :is(${selector})`)]
      .filter((el) => !el.parentElement!.closest(selector) && el.getClientRects().length > 0);
    const name = (el: HTMLElement) =>
      el.dataset.testid ?? el.querySelector('[data-testid]')?.getAttribute('data-testid') ?? el.textContent ?? '';
    const frame = panel.getBoundingClientRect();
    const boxes = controls.map((el) => {
      const full = el.getBoundingClientRect();
      const view = el.closest('[data-q-slot="ribbon-track"]')?.getBoundingClientRect() ?? frame;
      // Only what shows counts: the track clips a control scrolled past its edge.
      const box = { left: Math.max(full.left, view.left), right: Math.min(full.right, view.right), top: full.top, bottom: full.bottom };
      const shown = box.right - box.left > 1;
      const whole = full.left >= view.left - 1 && full.right <= view.right + 1;
      return { name: name(el), box, shown, whole };
    });
    const overlaps: string[] = [];
    boxes.forEach((a, i) => {
      for (const b of boxes.slice(i + 1)) {
        if (!a.shown || !b.shown) continue;
        const across = Math.min(a.box.right, b.box.right) - Math.max(a.box.left, b.box.left);
        const down = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top);
        if (across > 1 && down > 1) overlaps.push(`${a.name} / ${b.name}`);
      }
    });
    const texts = [...panel.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-group"] *')]
      .filter((el) => [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && /\p{L}{2}/u.test(n.textContent ?? '')));
    const spilled = texts.flatMap((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const text = range.getBoundingClientRect();
      if (!text.width) return [];
      for (let box: Element | null = el; box && !box.matches('[data-q-slot="ribbon-track"]') && box !== panel; box = box.parentElement) {
        // A control holds its own label, whether or not it would cut it off.
        if (getComputedStyle(box).overflow === 'visible' && !box.matches(selector)) continue;
        const r = box.getBoundingClientRect();
        if (text.left < r.left - 1 || text.right > r.right + 1 || text.top < r.top - 1 || text.bottom > r.bottom + 1) {
          return [el.textContent ?? ''];
        }
      }
      return [];
    });
    const inView = boxes.filter((b) => b.whole);
    return { all: boxes.map((b) => b.name), inView: inView.map((b) => b.name), overlaps, spilled };
  });
}

for (const viewport of [{ width: 1366, height: 768 }, { width: 1024, height: 768 }, { width: 760, height: 700 }]) {
  test(`labels 40% longer stay whole and reachable at ${viewport.width}px`, async ({ page }) => {
    await openTutorial(page, viewport);
    for (const tab of TABS) {
      await page.getByTestId(`ribbon-tab-${tab}`).click();
      expect(await lengthenRibbonLabels(page, tab), `${tab}: labels made longer`).toBeGreaterThan(0);
      const panel = page.getByTestId(`ribbon-panel-${tab}`);
      const track = panel.locator('[data-q-slot="ribbon-track"]');
      const settle = () => settledRibbon(track);
      await settle();
      const next = panel.locator('[data-q-slot="ribbon-scroll-next"]');
      const seen = new Set<string>();
      let lastScroll = -1;
      for (;;) {
        const now = await inspectRibbon(page, tab);
        expect(now.overlaps, `${tab}: controls that overlap`).toEqual([]);
        expect(now.spilled, `${tab}: text outside its box`).toEqual([]);
        now.inView.forEach((name) => seen.add(name));
        if (!(await next.isVisible())) {
          expect(now.all.filter((name) => !seen.has(name)), `${tab}: never in view`).toEqual([]);
          break;
        }
        // An arrow that no longer moves the track would loop forever: fail on it instead.
        const scroll = await track.evaluate((el) => Math.abs(el.scrollLeft));
        expect(scroll, `${tab}: the scroll arrow moves the track`).toBeGreaterThan(lastScroll);
        lastScroll = scroll;
        await next.click();
        await settle();
      }
    }
  });
}
