// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it } from 'vitest';
import type { ImageDiagnostic } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestImageDiagnostic, makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { InspectorImagesSection } from './InspectorImagesSection';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it.each<[string, Partial<ImageDiagnostic>, string]>([
  ['scene break ornament', { role: 'scene_break' }, 'bookOptions'],
  ['heading ornament', { role: 'chapter_heading_ornament' }, 'bookOptions'],
  ['drop cap without a chapter', { role: 'drop_cap' }, 'bookOptions'],
  ['title page artwork', { role: 'title_page' }, 'pageDesign'],
  ['divider artwork', { role: 'divider_page', node_id: 1 }, 'pageDesign'],
])('the %s action opens its Design dialog on the Design tab', async (_name, image, dialog) => {
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const handle = createStudioStore({ createClient: async () => createMockClient() });
  const { store } = handle;
  try {
    const structure = makeEpubReport();
    store.setState({
      structure, volumeSettings: makeTestVolumeSettings(), capabilities: structure.capabilities,
      activeVolumeId: 1, ribbonTab: 'print', canvasView: 'imposed',
    });
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <InspectorImagesSection
            warnings={[makeTestImageDiagnostic({ severity: 'critical', effective_dpi: 90, ...image })]}
            activePage={null}
            chapterTitles={new Map()}
            activeNodes={new Set([1])}
            resetKey="images"
            onTuneChapter={() => {}}
          />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    const actions = host.querySelectorAll<HTMLButtonElement>('button:not([data-testid="inspector-image-page"])');
    expect(actions).toHaveLength(1);
    act(() => actions[0]!.click());
    expect(store.getState().activeModal?.kind).toBe(dialog);
    expect(store.getState().ribbonTab).toBe('design');
  } finally {
    act(() => root.unmount());
    handle.dispose();
    host.remove();
  }
});
