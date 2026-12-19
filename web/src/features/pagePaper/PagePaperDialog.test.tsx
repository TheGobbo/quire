// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type {
  ImpositionPatch,
  SettingFields,
  SettingResetFields,
  StructuredWarning,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition, applyOptimisticTypography } from '@/state/store/helpers';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { PagePaperDialog } from './PagePaperDialog';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { PAGE_PAPER_PARTS, PAGE_PAPER_RESET_FIELDS } from './pagePaper.options';

/** The settings core changes and reports together, as `non_default` lists them. */
const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const COUPLED: readonly (readonly string[])[] = [
  ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'],
  ['page_size', 'trim_width_mm', 'trim_height_mm'],
  ['sheet_width_mm', 'sheet_height_mm'],
];

/** `non_default` after a write: the written settings join it, whole coupled groups at a time. */
function written<K extends string>(list: readonly K[], patch: object): K[] {
  const keys = Object.keys(patch).flatMap((key) => COUPLED.find((group) => group.includes(key)) ?? [key]);
  return [...new Set([...list, ...(keys as K[])])];
}

/** `non_default` after a reset puts the named settings back. */
function cleared<K extends string>(list: readonly K[], keys: readonly string[] = []): K[] {
  return list.filter((key) => !keys.includes(key));
}

const nonDefaultAfterReset = (
  { typography, imposition }: SettingFields,
  fields: SettingResetFields,
): SettingFields => ({ typography: cleared(typography, fields.typography), imposition: cleared(imposition, fields.imposition) });

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount(source: 'manuscript' | 'pdf' = 'manuscript') {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  // Both writes land on one book, as they do in the core.
  vi.mocked(client.setImposition).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticImposition(store.getState().volumeSettings!, patch);
    const { typography, imposition } = saved.non_default;
    return {
      ...saved,
      non_default: { typography, imposition: written(imposition, patch) },
      state_version: saved.state_version + 1,
    };
  });
  vi.mocked(client.setTypography).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticTypography(store.getState().volumeSettings!, patch);
    // The core reports the smallest page the margins leave its 20 mm text block on.
    const { layout } = saved;
    const { typography, imposition } = saved.non_default;
    return {
      ...saved,
      non_default: { typography: written(typography, patch), imposition },
      page_floor_width_mm: layout.margin_inner_mm + layout.margin_outer_mm + 20,
      page_floor_height_mm: layout.margin_top_mm + layout.margin_bottom_mm + 20,
      state_version: saved.state_version + 1,
    };
  });
  await store.getState().connectClient();
  if (source === 'pdf') {
    await store.getState().importPdf(makeFile('book.pdf', [0x25, 0x50]));
    store.getState().setRibbonTab('impose');
  } else {
    await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
    store.getState().setRibbonTab('typeset');
  }
  store.getState().setPagePaperOpen(true);
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <PagePaperDialog />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const byId = <T extends HTMLElement = HTMLElement>(id: string) =>
    document.querySelector<T>(`[data-testid="${id}"]`);
  const type = (id: string, value: number) => act(async () => {
    const field = byId<HTMLInputElement>(id)!;
    field.focus();
    setInputValue(field, String(value));
    field.blur();
  });
  const choose = async (id: string, label: string) => {
    await act(async () => byId(id)!.click());
    const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === label);
    await act(async () => option!.click());
  };
  const openSection = (id: 'paper' | 'margins') => act(async () => byId(`options-section-${id}`)!.click());
  const load = async (layout: TypographyPatch) => {
    await act(async () => {
      const next = await client.setTypography(1, layout);
      store.setState({ volumeSettings: next });
    });
  };
  return { store, client, byId, type, load, choose, openSection };
}

it('edits the imposition and the typography the ribbon and the other dialogs edit', async () => {
  const { store, byId, type, openSection } = await mount();
  const settings = () => store.getState().volumeSettings!;
  expect(byId('page-paper-dialog')).not.toBeNull();

  await openSection('margins');
  for (const [side, value] of [['inner', 21], ['outer', 13.5], ['top', 17], ['bottom', 22.5]] as const) {
    await type(`input-margin-${side}-dialog`, value);
    expect(settings().layout[`margin_${side}_mm`]).toBe(value);
  }

  await openSection('paper');
  const { sheet_width_mm: w, sheet_height_mm: h } = settings().imposition;
  const turned = w > h ? 'portrait' : 'landscape';
  await act(async () => byId(`sheet-orientation-${turned}-dialog`)!.click());
  expect(settings().imposition).toMatchObject({ sheet_width_mm: h, sheet_height_mm: w });

  // A change made elsewhere shows here at once: the fold field names the new fold.
  await act(async () => void store.getState().updateImposition({ format: 'quarto' }));
  expect(byId('select-impose-format-dialog')!.textContent).toContain('Quarto');
});

it('keeps nearby and turned page sizes editable and recognizes only the preset size', async () => {
  const { byId, load } = await mount();
  for (const [w, h] of [[148, 210], [152.4, 228.6], [110, 178], [156, 234]]) {
    for (const [width, height] of [[w, h], [w + 0.5, h], [w, h - 0.25], [h, w]]) {
      await load({ trim_width_mm: width, trim_height_mm: height });
      const exact = width === w && height === h;
      expect(byId<HTMLInputElement>('input-trim-width-dialog')?.value).toBe(exact ? undefined : String(width));
      expect(byId<HTMLInputElement>('input-trim-height-dialog')?.value).toBe(exact ? undefined : String(height));
    }
  }
});

it('accepts both ends of each core range for the page size and margins, and nothing past them', async () => {
  const { store, byId, load, type, openSection } = await mount();
  const settings = () => store.getState().volumeSettings!;
  const bounds = settings().bounds.layout;
  const fields = {
    'input-trim-width-dialog': 'trim_width_mm', 'input-trim-height-dialog': 'trim_height_mm',
    'input-margin-inner-dialog': 'margin_inner_mm', 'input-margin-outer-dialog': 'margin_outer_mm',
    'input-margin-top-dialog': 'margin_top_mm', 'input-margin-bottom-dialog': 'margin_bottom_mm',
  } as const;
  for (const [id, key] of Object.entries(fields)) {
    await openSection(key.startsWith('margin_') ? 'margins' : 'paper');
    for (const edge of ['min', 'max'] as const) {
      const value = bounds[key][edge];
      await load({
        trim_width_mm: bounds.trim_width_mm.max, trim_height_mm: bounds.trim_height_mm.max,
        margin_inner_mm: 0, margin_outer_mm: 0, margin_top_mm: 0, margin_bottom_mm: 0,
        [key]: value,
      });
      const before = settings().layout;
      expect(byId<HTMLInputElement>(id)!.value).toBe(String(value));
      await type(id, value);
      expect(settings().layout, id).toEqual(before);
      const outside = edge === 'min' ? value - 0.25 : value + 0.25;
      if (outside >= 0) {
        await type(id, outside);
        expect(settings().layout, id).toEqual(before);
      }
    }
  }
});

it('says how the current page fits under the page size and the fold', async () => {
  const { store, byId } = await mount();
  const summary = store.getState().volumeSettings!.imposition_summary;
  await act(async () => store.setState({
    volumeSettings: {
      ...store.getState().volumeSettings!,
      layout: { ...store.getState().volumeSettings!.layout, trim_width_mm: 148, trim_height_mm: 210 },
      imposition_summary: { ...summary, page_scale: 0.95 },
    },
  }));
  expect(byId('select-trim-preset-dialog')!.textContent).toContain('A5 (148 × 210 mm) · too big');
  expect(byId('page-room-note')!.textContent).toBe(
    'A5 prints at 95% on A4 folded once. To print it full size, pick a page size up to 143.5 × 200 mm.',
  );
  expect(byId('page-fit-line')!.textContent).toContain('95%');

  // The fixes come from the core with the volume settings.
  await act(async () => store.setState({
    volumeSettings: {
      ...store.getState().volumeSettings!,
      page_fit_fixes: { sheet: { name: 'A3', width_mm: 420, height_mm: 297 } },
    },
  }));
  expect(byId('page-room-note')!.textContent).toBe(
    'A5 prints at 95% on A4 folded once. To print it full size, use A3 paper.',
  );

  await act(async () => store.setState({
    volumeSettings: {
      ...store.getState().volumeSettings!,
      page_fit_fixes: null,
      imposition_summary: { ...summary, page_scale: 1 },
    },
  }));
  expect(byId('page-room-note')!.textContent).toBe('This paper and fold give pages up to 143.5 × 200 mm.');
});

it('marks as clickable only the drawn parts that lead to a field in this dialog', async () => {
  const { byId } = await mount();
  let foreign = 0;
  for (const view of ['page-paper-preview-sheet', 'page-paper-preview-pages']) {
    await act(async () => byId(view)!.click());
    const parts = Array.from(byId('page-paper-preview')!.querySelectorAll<HTMLElement>('[data-part]'));
    const own = (el: HTMLElement) =>
      el.dataset.part!.split(' ').some((p) => (PAGE_PAPER_PARTS as readonly string[]).includes(p));
    foreign += parts.filter((el) => !own(el)).length;
    for (const el of parts) {
      expect(el.hasAttribute('data-link'), `${view} ${el.dataset.part}`).toBe(own(el));
    }
  }
  // The reused drawings also draw heads, folios and marks that belong to other dialogs.
  expect(foreign).toBeGreaterThan(0);
});

it('offers the fold guides on the sheet, off at each opening, and no other sheet tool', async () => {
  const { store, byId } = await mount();
  const guides = () => byId('page-paper-preview')!.querySelector('[data-testid="schematic-guides"]');
  const toggle = () => byId('toggle-print-guides-dialog')!;
  // Impose Options keeps its own guides setting; this sheet starts without them.
  await act(async () => store.getState().setShowPrintGuides(true));
  expect(toggle().getAttribute('aria-pressed')).toBe('false');
  expect(guides()).toBeNull();
  for (const tool of ['impose-preview-side', 'impose-preview-inner-sheet', 'btn-rotate-preview']) {
    expect(byId(tool), tool).toBeNull();
  }

  await act(async () => toggle().click());
  expect(toggle().getAttribute('aria-pressed')).toBe('true');
  expect(guides()).not.toBeNull();
  expect(store.getState().showPrintGuides).toBe(true);

  await act(async () => store.getState().setPagePaperOpen(false));
  await act(async () => store.getState().setPagePaperOpen(true));
  expect(toggle().getAttribute('aria-pressed')).toBe('false');
  expect(guides()).toBeNull();
});

it('stops the page size at the smallest page the margins allow', async () => {
  const { store, byId, load, type } = await mount();
  const settings = () => store.getState().volumeSettings!;
  await load({ trim_width_mm: 120, trim_height_mm: 200, margin_inner_mm: 37, margin_outer_mm: 37 });
  expect(settings().page_floor_width_mm).toBe(94);
  expect(byId('page-floor-note')).toBeNull();
  // A size below the floor stops at it instead of reaching the core as a refused page.
  await type('input-trim-width-dialog', 93);
  expect(settings().layout.trim_width_mm).toBe(94);
  expect(byId('page-floor-note')!.textContent).toBe('Smallest page for these margins: 94 mm.');
  await type('input-trim-width-dialog', 95);
  expect(settings().layout.trim_width_mm).toBe(95);
  expect(byId('page-floor-note')).toBeNull();
});

it('resets Paper & Fit and Margins each with one core command, without touching the other', async () => {
  const { store, client, byId, load, openSection } = await mount();
  const settings = () => store.getState().volumeSettings!;
  const fontSize = settings().layout.font_size_pt + 1;
  await load({
    trim_width_mm: 150, trim_height_mm: 200, font_size_pt: fontSize, text_direction: 'rtl',
    margin_inner_mm: 21, margin_outer_mm: 13.5, margin_top_mm: 17, margin_bottom_mm: 22.5,
  });
  await act(async () => void store.getState().updateImposition({
    sheet_width_mm: 420, sheet_height_mm: 297, format: 'quarto', duplex_mode: 'manual_duplex',
    sheet_margin_mm: 8, page_direction: 'rtl',
  }));
  const { layout: bounds } = settings().bounds;
  // What the core's reset returns: the named settings back at a new book's values.
  vi.mocked(client.resetSettings).mockImplementation(async (_volume, fields) => {
    const current = store.getState().volumeSettings!;
    const named = (side: 'typography' | 'imposition', key: string) => fields[side]?.includes(key as never);
    const imposition = named('imposition', 'format')
      ? {
          ...current.imposition,
          sheet_width_mm: 297, sheet_height_mm: 210, format: 'folio' as const, sheet_margin_mm: 0,
          page_direction: 'ltr' as const,
        }
      : current.imposition;
    const layout = named('typography', 'page_size')
      ? { ...current.layout, page_size: 'fit_sheet' as const, trim_width_mm: 148.5, trim_height_mm: 210, text_direction: 'ltr' as const }
      : named('typography', 'margin_inner_mm')
        ? {
            ...current.layout,
            margin_inner_mm: bounds.margin_inner_mm.default,
            margin_outer_mm: bounds.margin_outer_mm.default,
            margin_top_mm: bounds.margin_top_mm.default,
            margin_bottom_mm: bounds.margin_bottom_mm.default,
          }
        : current.layout;
    return {
      ...current,
      imposition,
      layout,
      non_default: nonDefaultAfterReset(current.non_default, fields),
      state_version: current.state_version + 1,
    };
  });
  vi.mocked(client.setTypography).mockClear();
  vi.mocked(client.setImposition).mockClear();
  const reset = () => byId('page-paper-reset')!;
  const resetDone = () => reset().getAttribute('aria-disabled') === 'true';
  expect(reset().textContent).toBe('Reset Paper & Fit');
  expect(resetDone()).toBe(false);

  await act(async () => reset().click());
  await vi.waitFor(() => expect(settings().layout.page_size).toBe('fit_sheet'));
  // Only the section's own settings go out, and only those away from their default.
  expect(client.resetSettings).toHaveBeenCalledTimes(1);
  expect(client.resetSettings).toHaveBeenCalledWith(1, {
    typography: ['page_size', 'trim_width_mm', 'trim_height_mm', 'text_direction'],
    imposition: ['sheet_width_mm', 'sheet_height_mm', 'format', 'sheet_margin_mm', 'page_direction'],
  });
  expect(client.setTypography).not.toHaveBeenCalled();
  expect(client.setImposition).not.toHaveBeenCalled();
  expect(settings().imposition).toMatchObject({ format: 'folio', duplex_mode: 'manual_duplex', page_direction: 'ltr' });
  expect(settings().layout).toMatchObject({ font_size_pt: fontSize, text_direction: 'ltr', margin_inner_mm: 21 });
  expect(resetDone()).toBe(true);
  expect(byId<HTMLElement>('select-trim-preset-dialog')!.textContent).toContain('Fit paper & fold');

  await openSection('margins');
  expect(reset().textContent).toBe('Reset Margins');
  expect(resetDone()).toBe(false);
  await act(async () => reset().click());
  await vi.waitFor(() => expect(settings().layout.margin_inner_mm).toBe(bounds.margin_inner_mm.default));
  expect(client.resetSettings).toHaveBeenLastCalledWith(1, {
    typography: ['margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm'],
    imposition: [],
  });
  expect(settings().imposition.format).toBe('folio');
  expect(settings().non_default).toEqual({ typography: ['font_size_pt'], imposition: ['duplex_mode'] });
  expect(resetDone()).toBe(true);

  // Nothing left away from its default: no command goes out.
  let ok: boolean | undefined;
  await act(async () => {
    ok = await store.getState().resetSettings(PAGE_PAPER_RESET_FIELDS.paper);
  });
  expect(ok).toBe(true);
  expect(client.resetSettings).toHaveBeenCalledTimes(2);

  // A refused reset reports false, so the dialog keeps its picks.
  await act(async () => void store.getState().updateImposition({ format: 'quarto' }));
  vi.mocked(client.resetSettings).mockRejectedValueOnce(new Error('refused'));
  await act(async () => {
    ok = await store.getState().resetSettings(PAGE_PAPER_RESET_FIELDS.paper);
  });
  expect(ok).toBe(false);
  expect(client.resetSettings).toHaveBeenLastCalledWith(1, { typography: [], imposition: ['format'] });
});

it('saves a margin still being typed before the reset, and resets once while one is pending', async () => {
  const { store, client, byId, load, openSection } = await mount();
  const settings = () => store.getState().volumeSettings!;
  await load({ margin_inner_mm: 21 });
  const waiting: (() => void)[] = [];
  vi.mocked(client.resetSettings).mockImplementation(async (_volume, fields) => {
    await new Promise<void>((resolve) => waiting.push(resolve));
    const current = store.getState().volumeSettings!;
    const inner = current.bounds.layout.margin_inner_mm.default;
    return {
      ...current,
      layout: { ...current.layout, margin_inner_mm: inner },
      non_default: nonDefaultAfterReset(current.non_default, fields),
      state_version: current.state_version + 1,
    };
  });
  vi.mocked(client.setTypography).mockClear();
  await openSection('margins');
  const inner = byId<HTMLInputElement>('input-margin-inner-dialog')!;
  // Some browsers leave focus in the field when a button is clicked, so no blur saves it first.
  await act(async () => {
    inner.focus();
    setInputValue(inner, '30');
  });
  await act(async () => byId('page-paper-reset')!.click());
  await act(async () => byId('page-paper-reset')!.click());
  await vi.waitFor(() => expect(waiting.length).toBeGreaterThan(0));
  expect(vi.mocked(client.setTypography).mock.calls.map((call) => call[1])).toEqual([{ margin_inner_mm: 30 }]);
  await act(async () => {
    for (const resolve of waiting) resolve();
    await vi.waitFor(() => expect(settings().layout.margin_inner_mm).not.toBe(30));
  });
  await act(async () => inner.blur());
  await vi.waitFor(() => expect(store.getState().typographyPending).toBe(false));
  expect(client.resetSettings).toHaveBeenCalledTimes(1);
  expect(client.setTypography).toHaveBeenCalledTimes(1);
  expect(settings().layout.margin_inner_mm).toBe(settings().bounds.layout.margin_inner_mm.default);
});

it('shows Custom for a preset page size only while that size stays', async () => {
  const { byId, load } = await mount();
  const select = () => byId('select-trim-preset-dialog')!;
  const customShown = () => byId('input-trim-width-dialog') !== null;
  const chooseCustom = async () => {
    await act(async () => select().click());
    const custom = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) =>
      o.textContent?.startsWith('Custom'),
    );
    await act(async () => custom!.click());
  };
  await load({ trim_width_mm: 148, trim_height_mm: 210 });
  expect(customShown()).toBe(false);
  await chooseCustom();
  expect(customShown()).toBe(true);
  // Another setting changes: the size is the one Custom was chosen at.
  await load({ margin_inner_mm: 21 });
  expect(customShown()).toBe(true);
  // An undo or any other outside change brings back another preset size.
  await load({ trim_width_mm: 152.4, trim_height_mm: 228.6 });
  expect(customShown()).toBe(false);
  expect(select().textContent).toContain('Trade');
  // And back to the first size: Custom was for the earlier visit.
  await load({ trim_width_mm: 148, trim_height_mm: 210 });
  expect(customShown()).toBe(false);
});

it('keeps the typed sheet size when the orientation flips before the field is left', async () => {
  const { store, byId } = await mount();
  const settings = () => store.getState().volumeSettings!;
  await act(async () => void store.getState().updateImposition({ sheet_width_mm: 300, sheet_height_mm: 200 }));
  const width = byId<HTMLInputElement>('input-sheet-width-dialog')!;
  // Some browsers leave focus in the field when a button is clicked, so no blur saves it first.
  await act(async () => {
    width.focus();
    setInputValue(width, '320');
  });
  await act(async () => byId('sheet-orientation-portrait-dialog')!.click());
  await vi.waitFor(() => expect(store.getState().impositionPending).toBe(false));
  expect(settings().imposition).toMatchObject({ sheet_width_mm: 200, sheet_height_mm: 320 });
});

it('sets the binding direction as the imposition and the text direction as its own, each alone', async () => {
  const { store, client, choose } = await mount();
  const settings = () => store.getState().volumeSettings!;
  vi.mocked(client.setTypography).mockClear();
  vi.mocked(client.setImposition).mockClear();
  // The two sit together, the text direction right under the binding direction.
  const fields = [...document.querySelectorAll<HTMLElement>('[data-testid^="select-"]')].map((el) => el.dataset.testid);
  expect(fields.indexOf('select-text-direction')).toBe(fields.indexOf('select-page-direction') + 1);

  await choose('select-page-direction', 'RTL (Right-bound)');
  await vi.waitFor(() => expect(settings().imposition.page_direction).toBe('rtl'));
  expect(vi.mocked(client.setImposition).mock.calls.map((call) => call[1])).toEqual([{ page_direction: 'rtl' }]);
  expect(client.setTypography).not.toHaveBeenCalled();
  expect(settings().layout.text_direction).toBe('ltr');

  await choose('select-text-direction', 'Right to left (RTL)');
  await vi.waitFor(() => expect(settings().layout.text_direction).toBe('rtl'));
  expect(vi.mocked(client.setTypography).mock.calls.map((call) => call[1])).toEqual([{ text_direction: 'rtl' }]);
  expect(client.setImposition).toHaveBeenCalledTimes(1);
});

/** The warnings the real core's volume settings carry for a Markdown book after these patches. */
function coreVolumeWarnings(markdown: string, typography: TypographyPatch, imposition: ImpositionPatch) {
  initSync({ module: readFileSync(path.join(WEB_ROOT, 'src/wasm-pkg/quire_wasm_bg.wasm')) });
  const session = new WasmQuireSession();
  try {
    session.import_source_named('book.md', new TextEncoder().encode(markdown));
    const run = (cmd: unknown) => JSON.parse(session.execute_command(JSON.stringify(cmd))) as VolumeSettingsView;
    run({ set_typography: { volume_id: 1, patch: typography } });
    return run({ set_imposition: { volume_id: 1, patch: imposition } }).structured_warnings ?? [];
  } finally {
    session.free();
  }
}

it('notes under the text direction the mismatch the core reports, and only that', async () => {
  const { store, byId } = await mount();
  const show = (structured_warnings: StructuredWarning[]) => act(async () => store.setState({
    volumeSettings: { ...store.getState().volumeSettings!, structured_warnings },
  }));
  expect(byId('direction-mismatch-note')).toBeNull();
  await show(coreVolumeWarnings('# One\n\nText.\n', { text_direction: 'rtl' }, { page_direction: 'ltr' }));
  expect(byId('direction-mismatch-note')!.textContent).toBe(
    'Text direction is right-to-left while page direction is left-to-right; right-to-left books normally use right-bound pages.',
  );
  // A right-to-left language warning counts for this book only.
  const rtlBook = coreVolumeWarnings('---\nlang: he\n---\n\n# One\n\nText.\n', { text_direction: 'ltr' }, {});
  const own = rtlBook.find((w) => w.detail?.kind === 'book_rtl_direction_mismatch');
  expect(own?.detail).toMatchObject({ volume_id: 1, text_rtl: false, page_rtl: true });
  const otherBook = { ...own!, detail: { ...own!.detail!, volume_id: 2 } } as StructuredWarning;
  await show(rtlBook.map((w) => (w === own ? otherBook : w)));
  expect(byId('direction-mismatch-note')).toBeNull();
  expect(store.getState().activeVolumeId).toBe(1);
  await show(rtlBook);
  expect(byId('direction-mismatch-note')).not.toBeNull();
  await show(coreVolumeWarnings('# One\n\nText.\n', { text_direction: 'rtl' }, { page_direction: 'rtl' }));
  expect(byId('direction-mismatch-note')).toBeNull();
});

it('gives a PDF its paper, fold, fit, binding and source rotation on the sheet alone', async () => {
  const { store, client, byId, choose } = await mount('pdf');
  const settings = () => store.getState().volumeSettings!;
  expect(byId('page-paper-dialog')).not.toBeNull();
  expect(byId('options-section-margins')).toBeNull();
  expect(byId('page-paper-preview-pages')).toBeNull();
  for (const id of ['select-trim-preset-dialog', 'select-text-direction', 'input-margin-inner-dialog']) {
    expect(byId(id), id).toBeNull();
  }
  for (const id of ['select-sheet-preset-dialog', 'select-impose-format-dialog', 'input-sheet-margin',
    'select-scaling-mode', 'select-page-positioning', 'select-page-direction', 'select-source-rotation']) {
    expect(byId(id), id).not.toBeNull();
  }

  await choose('select-page-direction', 'RTL (Right-bound)');
  await vi.waitFor(() => expect(settings().imposition.page_direction).toBe('rtl'));
  expect(client.setTypography).not.toHaveBeenCalled();

  vi.mocked(client.resetSettings).mockImplementation(async (_volume, fields) => {
    const current = store.getState().volumeSettings!;
    return {
      ...current,
      imposition: { ...current.imposition, page_direction: 'ltr' },
      non_default: nonDefaultAfterReset(current.non_default, fields),
      state_version: current.state_version + 1,
    };
  });
  expect(byId('page-paper-reset')!.textContent).toBe('Reset Paper & Fit');
  await act(async () => byId('page-paper-reset')!.click());
  await vi.waitFor(() => expect(settings().imposition.page_direction).toBe('ltr'));
  expect(client.resetSettings).toHaveBeenCalledWith(1, { typography: [], imposition: ['page_direction'] });
});
