import { readFileSync } from 'node:fs';
import { expect, type Page, test } from './test';
import { openStudio } from './helpers';

/**
 * The ribbon grammar (web/src/ui/QToolbar.tsx), measured on every tab with a book open:
 * one-line command labels, one icon row and one label baseline for every command in every tab,
 * one group-label baseline, equal clear space on both sides of each separator (measured both box
 * to box and ink to ink: a plain command's ink is its icon and label, a field's is its box),
 * switch stacks inside the body, one width for ribbon number fields, no group that holds a single
 * plain command, no titles above ribbon fields, and no horizontal scroll at 1366.
 */

const TABS = ['file', 'structure', 'edit', 'typeset', 'impose'] as const;
const MIN_SEPARATOR_SPACE = 8;
/** Ink edges round to whole pixels and glyphs carry side bearings. */
const INK_TOLERANCE = 2;

interface TabMetrics {
  tab: string;
  overflow: number;
  commands: { id: string; iconTop: number; labelBottom: number; lines: number; clipped: boolean }[];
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
    const commands = [
      ...toolbar.querySelectorAll<HTMLElement>(
        '[data-q-slot="button"][data-q-variant="ribbon"], [data-q-slot="button"][data-q-variant="ribbonPrimary"]',
      ),
    ].map((btn) => {
      const label = btn.querySelector<HTMLElement>('[data-q-slot="ribbon-label"]')!;
      const icon = btn.firstElementChild!;
      const range = document.createRange();
      range.selectNodeContents(label);
      const lineTops = new Set([...range.getClientRects()].map((r) => Math.round(r.top)));
      return {
        id: btn.dataset.testid ?? label.textContent ?? '',
        iconTop: rect(icon).top,
        labelBottom: rect(label).bottom,
        lines: lineTops.size,
        clipped: label.scrollWidth > label.clientWidth + 1 || btn.scrollWidth > btn.clientWidth + 1,
      };
    });
    const groups = [...toolbar.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-group"]')];
    const controlSelector =
      '[data-q-slot="button"], [data-q-slot="select"], [data-q-slot="number-input"], [data-q-slot="switch"]';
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

for (const viewport of [
  { width: 1366, height: 768 },
  { width: 1024, height: 768 },
]) {
  test(`ribbon grammar holds on every tab at ${viewport.width}px`, async ({ page }) => {
    await openStudio(page, viewport);
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man');

    let reference: {
      iconTop: number;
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
        expect(c.lines, `${tab}/${c.id}: label on one line`).toBe(1);
        expect(c.clipped, `${tab}/${c.id}: label not clipped`).toBe(false);
      }
      reference ??= {
        iconTop: m.commands[0].iconTop,
        labelBottom: m.commands[0].labelBottom,
        groupLabelBottom: m.groupLabelBottoms[0],
        body: m.bodies[0],
        separatorSpace: m.separators[0]?.before ?? 0,
        inkSpace: null,
        switchTops: null,
      };
      for (const c of m.commands) {
        expect(Math.abs(c.iconTop - reference.iconTop), `${tab}/${c.id}: icon row`).toBeLessThanOrEqual(1);
        expect(Math.abs(c.labelBottom - reference.labelBottom), `${tab}/${c.id}: label baseline`).toBeLessThanOrEqual(1);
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

    // Custom sheet: every control in the field row is one field tall (the rotate button too), and
    // the W/H fields take the one ribbon number width.
    await sheetSelect.click();
    await page.getByRole('option', { name: /^Custom/ }).click();
    await expect(page.getByTestId('input-sheet-width')).toBeVisible();
    const sheetRow = await page.getByTestId('ribbon-panel-impose').evaluate((panel) => {
      const box = (sel: string) => {
        const el = panel.querySelector(`[data-testid="${sel}"]`)!;
        return (el.closest('[data-q-slot="number-input"]') ?? el).getBoundingClientRect();
      };
      return ['select-sheet-preset', 'btn-rotate-sheet', 'input-sheet-width', 'input-sheet-height'].map((id) => ({
        id,
        top: box(id).top,
        height: box(id).height,
        width: box(id).width,
      }));
    });
    for (const c of sheetRow) {
      expect(Math.abs(c.top - sheetRow[0].top), `${c.id}: top edge on the field row`).toBeLessThanOrEqual(0.5);
      expect(Math.abs(c.height - sheetRow[0].height), `${c.id}: one field height`).toBeLessThanOrEqual(0.5);
    }
    numberWidths.push(sheetRow[2].width, sheetRow[3].width);
    expect(
      Math.max(...numberWidths) - Math.min(...numberWidths),
      'ribbon number fields share one width in every tab',
    ).toBeLessThanOrEqual(0.5);

    // The same rule for the trim select: picking a trim size never moves the groups after it.
    await page.getByTestId('ribbon-tab-typeset').click();
    const trimSelect = page.getByTestId('select-trim-preset');
    const trimWidths: number[] = [];
    for (const name of [/^Trade/, /^A5/]) {
      await trimSelect.click();
      await page.getByRole('option', { name }).click();
      await expect(trimSelect).toContainText(name);
      trimWidths.push((await trimSelect.boundingBox())!.width);
    }
    expect(Math.abs(trimWidths[0] - trimWidths[1]), 'trim select keeps one width').toBeLessThanOrEqual(0.5);
  });
}

type Catalog = Record<string, string>;
const readCatalog = (rel: string): Catalog =>
  JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8')) as Catalog;
const CATALOGS = {
  en: readCatalog('../src/i18n/locales/en.json'),
  'pt-BR': readCatalog('../src/i18n/locales/pt-BR.json'),
  es: readCatalog('../src/i18n/locales/es.json'),
  fr: readCatalog('../src/i18n/locales/fr.json'),
  de: readCatalog('../src/i18n/locales/de.json'),
};
const ALL_LOCALES = ['en', 'pt-BR', 'es', 'fr', 'de'] as const;

/** Tutorial book open, tour closed: the tour card is meant to cover the canvas. */
async function openTutorial(page: Page, viewport: { width: number; height: number }) {
  await openStudio(page, viewport);
  await page.getByTestId('welcome-tutorial-book').click();
  await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man');
  await page.getByTestId('tour-exit').click();
  await expect(page.getByTestId('tour-bar')).toBeHidden();
}

/** The `auditLayout()` findings these tests read; each entry names the control it points at. */
interface BarAudit {
  overlappingControls: unknown[];
  occludedControls: unknown[];
  clippedControls: unknown[];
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

for (const locale of ['pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`compact header at 1024px in ${locale}`, () => {
    test.use({ locale });

    test('header and ribbon controls never overlap, and dialog labels stay in their column', async ({ page }) => {
      const viewport = { width: 1024, height: 768 };
      await openTutorial(page, viewport);
      for (const tab of TABS) {
        await page.getByTestId(`ribbon-tab-${tab}`).click();
        await expectCleanBars(page, tab);
      }
      const redo = (await page.getByTestId('btn-redo').boundingBox())!;
      const firstTab = (await page.getByTestId('ribbon-tab-file').boundingBox())!;
      expect(firstTab.x, 'redo stays clear of the first ribbon tab').toBeGreaterThanOrEqual(redo.x + redo.width);
      const title = (await page.getByTestId('project-title').boundingBox())!;
      expect(title.width, 'book title stays legible').toBeGreaterThanOrEqual(80);

      await page.getByTestId('ribbon-tab-impose').click();
      await page.getByTestId('ribbon-impose-options').click();
      const dialog = page.getByTestId('impose-options-dialog');
      await expect(dialog).toBeVisible();
      expect((await auditLayout(page)).clippedControls, 'impose options: clipped controls').toEqual([]);
      const cat = CATALOGS[locale];
      const custom = (await dialog.locator('label', { hasText: cat['impose.customSigs'] }).boundingBox())!;
      const range = (await dialog.locator('label', { hasText: cat['impose.pageRange'] }).boundingBox())!;
      expect(
        custom.x + custom.width <= range.x || range.x + range.width <= custom.x,
        'custom signatures label stays out of the page range column',
      ).toBe(true);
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

      await page.getByTestId('ribbon-tab-typeset').click();
      const panel = page.getByTestId('ribbon-panel-typeset');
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
      // Scrolling is smooth, and the button it moves toward goes away at the end of the track.
      const settle = async () => {
        let last = Number.NaN;
        await expect
          .poll(async () => {
            const now = await track.evaluate((el) => el.scrollLeft);
            const settled = now === last;
            last = now;
            return settled;
          })
          .toBe(true);
      };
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
