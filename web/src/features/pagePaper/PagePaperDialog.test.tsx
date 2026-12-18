// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { TypographyPatch } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition, applyOptimisticTypography } from '@/state/store/helpers';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { PagePaperDialog } from './PagePaperDialog';
import { PAGE_PAPER_PARTS } from './pagePaper.options';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount() {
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
    return { ...saved, state_version: saved.state_version + 1 };
  });
  vi.mocked(client.setTypography).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticTypography(store.getState().volumeSettings!, patch);
    return { ...saved, state_version: saved.state_version + 1 };
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  store.getState().setRibbonTab('typeset');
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
  const load = async (layout: TypographyPatch) => {
    await act(async () => {
      const next = await client.setTypography(1, layout);
      store.setState({ volumeSettings: next });
    });
  };
  return { store, client, byId, type, load };
}

it('edits the imposition and the typography the ribbon and the other dialogs edit', async () => {
  const { store, byId, type } = await mount();
  const settings = () => store.getState().volumeSettings!;
  expect(byId('page-paper-dialog')).not.toBeNull();

  for (const [side, value] of [['inner', 21], ['outer', 13.5], ['top', 17], ['bottom', 22.5]] as const) {
    await type(`input-margin-${side}-dialog`, value);
    expect(settings().layout[`margin_${side}_mm`]).toBe(value);
  }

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
  const { store, byId, load, type } = await mount();
  const settings = () => store.getState().volumeSettings!;
  const bounds = settings().bounds.layout;
  const fields = {
    'input-trim-width-dialog': 'trim_width_mm', 'input-trim-height-dialog': 'trim_height_mm',
    'input-margin-inner-dialog': 'margin_inner_mm', 'input-margin-outer-dialog': 'margin_outer_mm',
    'input-margin-top-dialog': 'margin_top_mm', 'input-margin-bottom-dialog': 'margin_bottom_mm',
  } as const;
  for (const [id, key] of Object.entries(fields)) {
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
  for (const view of ['page-paper-preview-sheet', 'page-paper-preview-pages']) {
    await act(async () => byId(view)!.click());
    const parts = Array.from(byId('page-paper-preview')!.querySelectorAll<HTMLElement>('[data-part]'));
    const own = (el: HTMLElement) =>
      el.dataset.part!.split(' ').some((p) => (PAGE_PAPER_PARTS as readonly string[]).includes(p));
    // The reused drawings also draw heads, folios and marks that belong to other dialogs.
    expect(parts.filter((el) => !own(el)).length, view).toBeGreaterThan(0);
    for (const el of parts) {
      expect(el.hasAttribute('data-link'), `${view} ${el.dataset.part}`).toBe(own(el));
    }
  }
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

it('resets the paper, fold, page size and margins to the core defaults and nothing else', async () => {
  const { store, byId, load } = await mount();
  const settings = () => store.getState().volumeSettings!;
  const { imposition: impBounds, layout: layoutBounds } = settings().bounds;
  const fontSize = settings().layout.font_size_pt + 1;
  await load({
    trim_width_mm: 150, trim_height_mm: 200, font_size_pt: fontSize,
    margin_inner_mm: 21, margin_outer_mm: 13.5, margin_top_mm: 17, margin_bottom_mm: 22.5,
  });
  await act(async () => void store.getState().updateImposition({
    sheet_width_mm: 420, sheet_height_mm: 297, format: 'quarto', duplex_mode: 'manual_duplex',
  }));
  const reset = () => byId('page-paper-reset')!;
  const resetDone = () => reset().getAttribute('aria-disabled') === 'true';
  expect(resetDone()).toBe(false);

  await act(async () => reset().click());
  await vi.waitFor(() => {
    expect(store.getState().typographyPending).toBe(false);
    expect(settings().imposition.format).toBe('folio');
  });
  expect(settings().imposition).toMatchObject({
    sheet_width_mm: impBounds.sheet_width_mm.default,
    sheet_height_mm: impBounds.sheet_height_mm.default,
    duplex_mode: 'manual_duplex',
  });
  for (const key of [
    'trim_width_mm', 'trim_height_mm', 'margin_inner_mm', 'margin_outer_mm', 'margin_top_mm', 'margin_bottom_mm',
  ] as const) {
    expect(settings().layout[key], key).toBe(layoutBounds[key].default);
  }
  expect(settings().layout.font_size_pt).toBe(fontSize);
  expect(resetDone()).toBe(true);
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
