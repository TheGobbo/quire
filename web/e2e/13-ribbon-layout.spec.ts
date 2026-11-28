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
    const separators = [...toolbar.querySelectorAll('[data-q-slot="ribbon-separator"]')].map((sep) => {
      const s = rect(sep);
      return {
        before: s.left - rect(sep.previousElementSibling!).right,
        after: rect(sep.nextElementSibling!).left - s.right,
      };
    });
    // Visible ink of a group body: a plain (unfilled) button draws only its icon and label; a
    // filled button, a field and a switch row draw their box.
    const inkEdges = (group: Element) => {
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
        before: s.left - inkEdges(sep.previousElementSibling!).right,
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
      overflow: toolbar.scrollWidth - toolbar.clientWidth,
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
