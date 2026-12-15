// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import { createMockClient, createReplyQueue, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { IllustrationsDialog } from './IllustrationsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('IllustrationsDialog edit ownership and recovery', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  async function openIllustrations(
    first = makeTestImageDiagnostic({ asset_id: 'fig-1.png' }),
    focusOccurrenceKey?: string,
  ) {
    const second = makeTestImageDiagnostic({ asset_id: 'fig-2.png', dpi_cap_eligible: true });
    const inspectImages = vi.fn(async () => [first, second]);
    const client = createMockClient({ inspectImages });
    const configureImage = vi.mocked(client.configureImage);
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    store.getState().setImagesModalOpen(true, first.asset_id, focusOccurrenceKey);

    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    await act(async () => {
      root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <IllustrationsDialog />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      );
    });

    const replies = createReplyQueue(client);
    const drain = async () => {
      await act(async () => { await replies.drain(); });
    };
    const input = (id: string) =>
      document.querySelector<HTMLInputElement>(`[data-testid="${id}"]`)!;
    const click = async (id: string) => {
      await act(async () => { document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!.click(); });
    };
    const dispose = () => {
      act(() => root.unmount());
      handle.dispose();
    };
    return { store, configureImage, inspectImages, replies, drain, input, click, dispose };
  }

  it('guards a pending batch from reload and orders later edits after it', async () => {
    const first = makeTestImageDiagnostic({
      dpi_cap_eligible: true,
      limits: {
        dpi_marks: [{ dpi: 150, width_pct: 100, zoom: 2, severity_below: 'critical', is_cap: true }],
        column_width_mm: 116, min_width_mm: 10, held_by: 'none', visible_px: 600,
      },
    });
    const { replies, click, drain, dispose } = await openIllustrations(first);
    const guarded = () => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
    try {
      expect(guarded()).toBe(false);
      await click('image-dpi-all-off');
      expect(guarded()).toBe(true);
      expect(replies.nextDue()?.name).toBe('setImageDpiCaps');
      await click('image-cap-natural-switch');
      expect(replies.calls.some((call) => call.name === 'configureImage')).toBe(false);
      await drain();
      expect(replies.calls.some((call) => call.name === 'configureImage')).toBe(true);
      expect(guarded()).toBe(false);
    } finally {
      dispose();
    }
  });

  it.each([false, true])(
    'keeps text entered during a close until that caption is saved (repeated=%s)',
    async (repeated) => {
      const first = makeTestImageDiagnostic({
        occurrences: repeated ? [0, 1].map((block_index) => ({
          occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Title', block_index,
        })) : undefined,
      });
      const { store, configureImage, drain, input, click, dispose } = await openIllustrations(first);
      try {
        const caption = input(repeated ? 'image-caption-input-1' : 'image-caption-input');
        act(() => setInputValue(caption, 'First'));
        await click('images-close');
        expect(configureImage).toHaveBeenCalledTimes(1);
        act(() => setInputValue(caption, 'Revised'));
        await drain();
        expect(store.getState().activeModal?.kind).toBe('images');
        expect(caption.value).toBe('Revised');

        // Enter, blur and Close can all wait for the same reply.
        const enter = () => caption.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
        act(() => { enter(); });
        act(() => setInputValue(caption, 'Final'));
        act(() => { enter(); });
        await click('images-close');
        await drain();
        expect(configureImage).toHaveBeenCalledTimes(3);
        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, repeated
          ? { occurrence_caption_overrides: { '1:1': 'Final' } }
          : { caption_override: 'Final', occurrence_caption_overrides: null });
        expect(store.getState().activeModal).toBeNull();
      } finally {
        dispose();
      }
    },
  );

  it.each([false, true])('reasserts a restored caption after a lost save reply (repeated=%s)', async (repeated) => {
    const first = makeTestImageDiagnostic({
      source_caption: 'Original',
      occurrences: repeated ? [0, 1].map((block_index) => ({
        occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Chapter', block_index, source_caption: 'Original',
      })) : undefined,
    });
    const { configureImage, input, click, drain, dispose } = await openIllustrations(first);
    try {
      configureImage.mockRejectedValueOnce(new TypeError('Failed to fetch'));
      const caption = input(repeated ? 'image-caption-input-1' : 'image-caption-input');
      act(() => setInputValue(caption, 'Unwanted'));
      await click('images-close');
      await drain();
      expect(caption.value).toBe('Unwanted');
      act(() => setInputValue(caption, 'Original'));
      await click('images-close');
      await drain();
      expect(configureImage).toHaveBeenCalledTimes(2);
      expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, repeated
        ? { occurrence_caption_overrides: { '1:1': null } }
        : { caption_override: null, occurrence_caption_overrides: null });
    } finally {
      dispose();
    }
  });

  it.each([0, 1])(
    'preserves the accepted edit to occurrence %i during a sibling reset when inventory reads fail',
    async (edited) => {
      const occurrences = ['1:0', '1:2.1'].map((occurrence_key, i) => ({
        occurrence_key, node_id: 1, block_index: 2 * i, node_title: 'Title',
        source_caption: `Original ${i}`, caption_override: 'Shared',
        severity: 'low' as const, effective_dpi: 165 + i,
      }));
      const first = makeTestImageDiagnostic({ caption_override: 'Shared', occurrences });
      const { configureImage, inspectImages, click, input, drain, dispose } = await openIllustrations(first);
      try {
        inspectImages.mockRejectedValue(new Error('Inventory unavailable'));
        const changed = occurrences[edited].occurrence_key;
        const reset = occurrences[1 - edited].occurrence_key;
        const spec = { ...makeTestImageDiagnostic({ rotation: 'deg90' }), caption_override: null };
        configureImage
          .mockResolvedValueOnce({ ...spec, caption_override: 'Shared' })
          .mockResolvedValueOnce({ ...spec, occurrence_caption_overrides: { [changed]: 'Edited', [reset]: 'Shared' } })
          .mockResolvedValueOnce({ ...spec, occurrence_caption_overrides: { [changed]: 'Edited' } });

        await click('image-tab-image');
        await click('image-rotate-cw');
        await drain();
        await click('image-tab-page');
        const field = input(edited ? 'image-caption-input-1' : 'image-caption-input');
        expect(field.value).toBe('Shared');
        expect(input('image-dpi-badge').textContent).toBe('DPI unavailable');
        expect(input('image-caption-occurrences').textContent).not.toMatch(/\d+ DPI/);
        act(() => setInputValue(field, 'Edited'));
        act(() => { field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
        await click(edited ? 'image-caption-reset' : 'image-caption-reset-1');
        await drain();

        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, {
          occurrence_caption_overrides: { [reset]: null },
        });
        expect(input(edited ? 'image-caption-input-1' : 'image-caption-input').value).toBe('Edited');
        expect(input(edited ? 'image-caption-input' : 'image-caption-input-1').value)
          .toBe(occurrences[1 - edited].source_caption);
      } finally {
        dispose();
      }
    },
  );

  it.each(['Updated', 'Shared'])(
    'resolves a caption submitted during an image reset against the restored source (%s)',
    async (next) => {
      const occurrences = [0, 1].map((block_index) => ({
        occurrence_key: `1:${block_index}`, node_id: 1, block_index, node_title: 'Title',
        source_caption: `Original ${block_index}`,
      }));
      const first = makeTestImageDiagnostic({
        caption_override: 'Shared',
        occurrences: occurrences.map((occ) => ({ ...occ, caption_override: 'Shared' })),
      });
      const { configureImage, inspectImages, click, input, drain, dispose } = await openIllustrations(first);
      try {
        inspectImages.mockResolvedValue([makeTestImageDiagnostic({ occurrences })]);
        await click('image-reset-defaults');
        const field = input('image-caption-input');
        act(() => setInputValue(field, 'Changing'));
        act(() => setInputValue(field, next));
        act(() => { field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
        await drain();
        expect(configureImage).toHaveBeenLastCalledWith(first.asset_id, {
          occurrence_caption_overrides: { '1:0': next },
        });
      } finally {
        dispose();
      }
    },
  );

  it('keeps a refused caption reset editable and waits for it before leaving', async () => {
    const first = makeTestImageDiagnostic({ caption_override: 'Saved' });
    const { store, configureImage, drain, input, click, dispose } = await openIllustrations(first);
    try {
      configureImage.mockRejectedValueOnce(new Error('session lost'));
      const caption = input('image-caption-input');
      act(() => setInputValue(caption, 'Unsubmitted'));
      await click('image-caption-reset');
      await click('images-close');
      await drain();
      expect(store.getState().activeModal?.kind).toBe('images');
      expect(caption.value).toBe('Unsubmitted');
      expect(input('image-caption-error')).not.toBeNull();
    } finally {
      dispose();
    }
  });

  const widthSlider = () =>
    document.querySelector<HTMLInputElement>('[data-testid="image-slider-width"] input')!;
  const pointer = (type: string) => {
    act(() => { widthSlider().dispatchEvent(new PointerEvent(type, { bubbles: true })); });
  };

  it('keeps a new pointer drag through an earlier width acknowledgement', async () => {
    const { configureImage, drain, dispose } = await openIllustrations();
    try {
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '80'));
      pointer('pointerup');
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '30'));
      await drain();
      expect(widthSlider().value).toBe('30');
      pointer('pointerup');
      await drain();
      expect(configureImage).toHaveBeenLastCalledWith('fig-1.png', { width_percent: 30 });
    } finally {
      dispose();
    }
  });

  it('retries a failed edit only on the original illustration when switching or closing', async () => {
    const { store, configureImage, click, drain, dispose } = await openIllustrations();
    try {
      configureImage.mockRejectedValueOnce(new Error('session lost'));
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '80'));
      pointer('pointerup');
      await click('image-rail-card-fig-2.png');
      await drain();
      expect(store.getState().selectedImageAssetId).toBe('fig-1.png');
      await click('images-close');
      await drain();
      expect(configureImage.mock.calls).toEqual([
        ['fig-1.png', { width_percent: 80 }],
        ['fig-1.png', { width_percent: 80 }],
      ]);
    } finally {
      dispose();
    }
  });

  it('opens an excluded chapter’s image without redirecting edits to a printed sibling', async () => {
    const first = makeTestImageDiagnostic({
      asset_id: 'excluded.png',
      used_in_node_ids: [9],
      occurrences: [{ occurrence_key: '9:2', node_id: 9, node_title: 'Appendix', block_index: 2, source_caption: 'Excluded' }],
    });
    const { input, click, configureImage, drain, dispose } = await openIllustrations(first, '9:2');
    try {
      const caption = input('image-caption-input');
      expect(caption.value).toBe('Excluded');
      act(() => setInputValue(caption, 'Revised'));
      await click('images-close');
      await drain();
      expect(configureImage.mock.calls).toEqual([
        ['excluded.png', { caption_override: 'Revised', occurrence_caption_overrides: null }],
      ]);
    } finally {
      dispose();
    }
  });

  it.each(['inline', 'full_page_plate'] as const)(
    'links the %s preview back to the exact caption opened from Text or selected in the form',
    async (placement) => {
      const first = makeTestImageDiagnostic({
        placement,
        occurrence_key: '1:0',
        occurrences: [0, 1].map((block_index) => ({
          occurrence_key: `1:${block_index}`, node_id: 1, node_title: 'Chapter', block_index,
          source_caption: `Map ${block_index}`, effective_caption: `Map ${block_index}`,
        })),
      });
      const { input, click, dispose } = await openIllustrations(first, '1:1');
      try {
        for (const [step, index] of [1, 0, 1].entries()) {
          const caption = input(index ? 'image-caption-input-1' : 'image-caption-input');
          if (step > 0) act(() => caption.focus());
          expect(input('image-preview-caption').textContent).toBe(`Map ${index}`);
          act(() => caption.blur());
          await click('image-preview-caption');
          await vi.waitFor(() => expect(document.activeElement === caption).toBe(true));
        }
      } finally {
        dispose();
      }
    },
  );

  it('keeps any newer caption through a reset and pending selection change', async () => {
    const first = makeTestImageDiagnostic({ caption_override: 'Saved' });
    const { store, click, input, drain, dispose } = await openIllustrations(first);
    try {
      await click('image-reset-defaults');
      await click('image-rail-card-fig-2.png');
      const owner = store.getState().selectedImageAssetId;
      act(() => setInputValue(input('image-caption-input'), 'New edit'));
      await drain();
      expect(store.getState().selectedImageAssetId).toBe(owner);
      expect(input('image-caption-input').value).toBe('New edit');
    } finally {
      dispose();
    }
  });

  it('composes consecutive rotation steps before the first reply', async () => {
    const { configureImage, click, drain, dispose } = await openIllustrations();
    try {
      await click('image-tab-image');
      await click('image-rotate-cw');
      await click('image-rotate-cw');
      await drain();
      expect(configureImage).toHaveBeenLastCalledWith('fig-1.png', { rotation: 'deg180' });
    } finally {
      dispose();
    }
  });

  it('cancels a pending replacement picker when the reader selects another image', async () => {
    const { store, click, input, drain, dispose } = await openIllustrations();
    try {
      const picker = vi.spyOn(input('image-replace-file-input'), 'click');
      act(() => setInputValue(input('image-caption-input'), 'Revised'));
      await click('image-replace-one');
      await click('image-rail-card-fig-2.png');
      await drain();
      expect(store.getState().selectedImageAssetId).toBe('fig-2.png');
      expect(picker).not.toHaveBeenCalled();
    } finally {
      dispose();
    }
  });

  it('releases the width draft on pointer cancellation so Close still works', async () => {
    const { store, click, drain, dispose } = await openIllustrations();
    try {
      pointer('pointerdown');
      act(() => setInputValue(widthSlider(), '30'));
      pointer('pointercancel');
      await click('images-close');
      await drain();
      expect(store.getState().activeModal).toBeNull();
    } finally {
      dispose();
    }
  });

  it('keeps IllustrationsDialog open and preserves patch drafts when configureImage rejects at close', async () => {
    const { store, configureImage, drain, dispose } = await openIllustrations();
    configureImage.mockRejectedValue(new Error('session lost'));

    // Switch to Image tab and change the Contrast slider (debounced step commit).
    const imageTab = document.querySelector<HTMLButtonElement>('[data-testid="image-tab-image"]');
    expect(imageTab).not.toBeNull();
    await act(async () => {
      imageTab!.click();
    });

    const contrastSlider = document.querySelector<HTMLInputElement>(
      '[data-testid="image-slider-contrast"] input[type="range"], input[data-testid="image-slider-contrast"]',
    );
    expect(contrastSlider).not.toBeNull();
    act(() => {
      setInputValue(contrastSlider!, '1.3');
    });

    const closeBtn = document.querySelector<HTMLButtonElement>('[data-testid="images-close"]');
    expect(closeBtn).not.toBeNull();
    await act(async () => {
      closeBtn!.click();
    });
    await drain();

    expect(configureImage).toHaveBeenCalled();
    expect(store.getState().activeModal?.kind).toBe('images');

    configureImage.mockClear();
    act(() => {
      store.setState({ projectGen: store.getState().projectGen + 1 });
    });
    dispose();
    expect(configureImage).not.toHaveBeenCalled();
  });
});
