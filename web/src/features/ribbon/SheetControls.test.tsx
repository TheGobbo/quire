// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import type { ImpositionPatch } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { setInputValue } from '@/state/store/testHarness';
import { SheetControls } from './SheetControls';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('keeps the typed sheet size when the orientation flips before the field is left', async () => {
  const imp = { ...makeTestVolumeSettings().imposition, sheet_width_mm: 300, sheet_height_mm: 200 };
  const onPatch = vi.fn<(patch: ImpositionPatch) => void>();
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <SheetControls imp={imp} onPatch={onPatch} />
    </I18nProvider>,
  ));
  const width = host.querySelector<HTMLInputElement>('[data-testid="input-sheet-width"]')!;
  // Some browsers leave focus in the field when a button is clicked, so no blur saves it first.
  await act(async () => {
    width.focus();
    setInputValue(width, '320');
  });
  await act(async () => host.querySelector<HTMLElement>('[data-testid="sheet-orientation-portrait"]')!.click());
  expect(onPatch).toHaveBeenLastCalledWith({ sheet_width_mm: 200, sheet_height_mm: 320 });
});
