// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { QuireError, type TypographyPatch } from '@/client/types';
import { defaultTranslator, I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, createReplyQueue, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { TypesetTab } from './TypesetTab';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount() {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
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
        <TypesetTab fontFamilies={['Liberation Serif']} />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const settings = () => store.getState().volumeSettings!;
  const load = async (layout: TypographyPatch) => {
    await act(async () => {
      const next = await client.setTypography(1, layout);
      store.setState({ volumeSettings: next });
    });
  };
  const input = (id: string) =>
    host.querySelector<HTMLInputElement>(`[data-testid="input-${id}"]`)!;
  const type = (id: string, value: number) => act(async () => {
    const field = input(id);
    field.focus();
    setInputValue(field, String(value));
    field.blur();
  });
  const notices = () => store.getState().toasts.filter(
    (toast) => toast.message === defaultTranslator.t('toast.leadingAdjusted'),
  );
  const leave = () => act(() => root.render(null));
  return { store, client, settings, load, input, type, notices, leave };
}

it('keeps nearby and rotated trims editable and recognizes only the ordered preset', async () => {
  const { load, input } = await mount();
  for (const [w, h] of [[148, 210], [152.4, 228.6], [110, 178], [156, 234]]) {
    for (const [width, height] of [[w, h], [w + 0.5, h], [w, h - 0.25], [h, w]]) {
      await load({ trim_width_mm: width, trim_height_mm: height });
      if (width === w && height === h) {
        expect(input('trim-width')).toBeNull();
        expect(input('trim-height')).toBeNull();
      } else {
        expect(input('trim-width')?.value).toBe(String(width));
        expect(input('trim-height')?.value).toBe(String(height));
      }
    }
  }
});

it('accepts both ends of each core range without clamping a reopened book on blur', async () => {
  const { settings, load, type, input } = await mount();
  const bounds = settings().bounds.layout;
  const fields = {
    'trim-width': 'trim_width_mm', 'trim-height': 'trim_height_mm',
    'margin-inner': 'margin_inner_mm', 'margin-outer': 'margin_outer_mm',
    'margin-top': 'margin_top_mm', 'margin-bottom': 'margin_bottom_mm',
    'font-size': 'font_size_pt', leading: 'leading_pt', indent: 'indent_em',
  } as const;
  for (const [id, key] of Object.entries(fields)) {
    for (const edge of ['min', 'max'] as const) {
      const value = bounds[key][edge];
      await load({
        trim_width_mm: bounds.trim_width_mm.max, trim_height_mm: bounds.trim_height_mm.max,
        margin_inner_mm: 0, margin_outer_mm: 0, margin_top_mm: 0, margin_bottom_mm: 0,
        font_size_pt: bounds.font_size_pt[edge], leading_pt: bounds.leading_pt[edge],
        [key]: value,
      });
      const before = settings().layout;
      expect(input(id).value).toBe(String(value));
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

it('keeps manual leading within the inclusive ratio limits, even off the step grid', async () => {
  const { settings, load, type, notices } = await mount();
  for (const [font_size_pt, leading_pt, size] of [
    [28, 100, 27.5], [10, 13.75, 11.25], [12, 14.25, 14.25], [12, 41, 10.25],
  ]) {
    await load({ font_size_pt, leading_pt });
    await type('font-size', size);
    expect(settings().layout).toMatchObject({ font_size_pt: size, leading_pt });
    expect(notices()).toHaveLength(0);
  }
});

it('adjusts only incompatible leading to the core ratio on the half-point grid', async () => {
  const { settings, load, type, notices } = await mount();
  for (const [font_size_pt, leading_pt, size] of [
    [10, 13.5, 72], [18, 18, 18.5], [12, 48, 11.5],
  ]) {
    await load({ font_size_pt, leading_pt });
    const expected = Math.round(size * settings().bounds.layout.leading_ratio.default * 2) / 2;
    await type('font-size', size);
    expect(settings().layout).toMatchObject({ font_size_pt: size, leading_pt: expected });
    expect(notices()).toHaveLength(1);
    await load({ font_size_pt, leading_pt });
    expect(notices()).toHaveLength(0);
  }
});

it('acknowledges a rapid series only once, and only if the adjustment survives', async () => {
  const { settings, load, type, client, notices } = await mount();
  await load({ font_size_pt: 10, leading_pt: 13.5 });
  const queue = createReplyQueue(client);
  const flush = () => act(async () => { await queue.drain(); });
  for (const size of [14, 20, 20.5, 21]) await type('font-size', size);
  expect(notices()).toHaveLength(0);
  await flush();
  expect(settings().layout).toMatchObject({ font_size_pt: 21, leading_pt: 27 });
  expect(notices()).toHaveLength(1);

  await type('font-size', 32);
  await type('leading', 42.25);
  await type('font-size', 32.5);
  await flush();
  expect(settings().layout).toMatchObject({ font_size_pt: 32.5, leading_pt: 42.25 });
  expect(notices()).toHaveLength(0);
});

it('restores both fields and skips the adjustment notice if the write is refused', async () => {
  const { settings, load, type, client, notices } = await mount();
  await load({ font_size_pt: 10, leading_pt: 13.5 });
  const before = settings().layout;
  vi.spyOn(client, 'setTypography').mockRejectedValueOnce(new QuireError('refused', 'invalid_layout'));
  await type('font-size', 24);
  expect(settings().layout).toEqual(before);
  expect(notices()).toHaveLength(0);
});

it('drops a held adjustment when leaving the tab and preserves other notices', async () => {
  const { store, load, type, client, notices, leave } = await mount();
  await load({ font_size_pt: 10, leading_pt: 13.5 });
  const queue = createReplyQueue(client);
  await type('font-size', 32);
  leave();
  await act(async () => {
    store.getState().pushToast('neutral', 'another action');
    await queue.drain();
  });
  expect(notices()).toHaveLength(0);
  expect(store.getState().toasts.map((toast) => toast.message)).toContain('another action');
});
