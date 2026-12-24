// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished } from 'vitest';
import type { BookPageEntry, ImageDiagnostic } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestImageDiagnostic, makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { InspectorImagesSection } from './InspectorImagesSection';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** Draws one warning on the Print tab and returns its actions, without the link to its page. */
async function mount(image: Partial<ImageDiagnostic>, bookPages?: BookPageEntry[]) {
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const { store, dispose } = createStudioStore({ createClient: async () => createMockClient() });
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  const structure = makeEpubReport();
  store.setState({
    structure, volumeSettings: { ...makeTestVolumeSettings(), book_pages: bookPages },
    capabilities: structure.capabilities,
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
  const actions = [
    ...host.querySelectorAll<HTMLButtonElement>('button:not([data-testid="inspector-image-page"])'),
  ];
  return { store, actions };
}

it.each<[string, Partial<ImageDiagnostic>, string]>([
  ['scene break ornament', { role: 'scene_break' }, 'bookOptions'],
  ['heading ornament', { role: 'chapter_heading_ornament' }, 'bookOptions'],
  ['drop cap without a chapter', { role: 'drop_cap' }, 'bookOptions'],
  ['title page artwork', { role: 'title_page' }, 'pageDesign'],
  ['divider artwork', { role: 'divider_page', node_id: 1 }, 'pageDesign'],
])('the %s action opens its Design dialog on the Design tab', async (_name, image, dialog) => {
  const { store, actions } = await mount(image);
  expect(actions).toHaveLength(1);
  act(() => actions[0]!.click());
  expect(store.getState().activeModal?.kind).toBe(dialog);
  expect(store.getState().ribbonTab).toBe('design');
});

it.each(['title_page', 'end_page'] as const)('opens the Ornament tab of the %s from its warning', async (kind) => {
  const { store, actions } = await mount({ role: `${kind}_ornament` });
  expect(actions).toHaveLength(1);
  expect(actions[0].getAttribute('aria-label')).toContain('Book Pages · Ornament');
  act(() => actions[0].click());
  expect(store.getState().activeModal).toMatchObject({
    kind: 'pageDesign', target: { kind, openTab: 'ornament' },
  });
  expect(store.getState().ribbonTab).toBe('design');
});

const divider = (node_id: number, title: string, change?: Partial<BookPageEntry>): BookPageEntry => ({
  key: { kind: 'divider_page', node_id }, title, enabled: true, level: 1, has_artwork: false,
  chapters_after: 1, exact: true, page: node_id, facing: 'none', ...change,
});

it.each([
  ['has no artwork', {}],
  ['has artwork that does not load', { has_artwork: true, artwork_fallback: true }],
])('the divider ornament action opens the first divider page that prints it: one that %s', async (_name, second) => {
  const { store, actions } = await mount({ role: 'divider_ornament' }, [
    divider(3, 'Continued', { enabled: false, inactive_reason: 'divider_continued' }),
    divider(5, 'Plate', { has_artwork: true }),
    divider(7, 'Part Two', second),
    divider(9, 'Part Three'),
  ]);
  expect(actions).toHaveLength(1);
  act(() => actions[0]!.click());
  expect(store.getState().activeModal).toMatchObject({
    kind: 'pageDesign',
    target: { kind: 'divider_page', nodeId: 7, title: 'Part Two', openTab: 'ornament' },
  });
  expect(store.getState().ribbonTab).toBe('design');
});

it('a divider ornament that no page prints has no action', async () => {
  for (const pages of [[], [divider(5, 'Plate', { has_artwork: true })]]) {
    expect((await mount({ role: 'divider_ornament' }, pages)).actions).toEqual([]);
  }
});
