// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import {
  type BookPageEntry, type LayoutSpec, type PageOrnamentPatch, QuireError, type TypographyPatch,
} from '@/client/types';
import { changedMembers } from '@/features/changedMembers';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticTypography } from '@/state/store/helpers';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import {
  createMockClient, createReplyQueue, makeFile, makePreview, setInputValue,
} from '@/state/store/testHarness';
import { type PageDesignTarget, StudioStoreContext } from '@/state/studioStore';
import { PHONE_LAYOUT_MEDIA_QUERY } from '@/ui';
import { BOOK_PAGES_RESET_FIELDS } from './bookPages.options';
import { BookPagesDialog } from './BookPagesDialog';
import { makeNewAddedPage } from './bookPagesModel';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function control(id: string) {
  const el = document.querySelector<HTMLInputElement>(`[data-testid="${id}"]`);
  if (!el) throw new Error(`Missing control ${id}`);
  return el;
}

const click = (id: string) => act(async () => control(id).click());
const edit = (id: string, text: string) => act(async () => {
  const el = control(id);
  if (el.tagName !== 'TEXTAREA') {
    setInputValue(el, text);
    return;
  }
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(el, text);
  el.dispatchEvent(new Event('input', { bubbles: true }));
});
const selected = (id: string) => control(id).getAttribute('aria-selected') === 'true';

const title = { kind: 'title_page' } as const;
const end = { kind: 'end_page' } as const;
const insert = { kind: 'added_page', id: 'quote' } as const;
const divider = { kind: 'divider_page', nodeId: 1, title: 'Part I' } as const;
const leaf = (key: BookPageEntry['key'], name: string): BookPageEntry => ({
  key, title: name, enabled: true, level: 0, has_artwork: false, chapters_after: 0,
  exact: true, page: 1, facing: 'none',
});

async function open(
  target: PageDesignTarget,
  refuse: boolean | QuireError = false,
  compiled = false,
  layout: TypographyPatch = {},
  page: Partial<BookPageEntry> = {},
) {
  const defaults = makeTestVolumeSettings().layout;
  let settings = makeTestVolumeSettings();
  const save = (patch: TypographyPatch) => {
    const next = applyOptimisticTypography(settings, patch);
    const typography = Object.values(BOOK_PAGES_RESET_FIELDS).flatMap((fields) => fields.typography)
      .filter((key) => changedMembers(defaults[key], next.layout[key]));
    settings = {
      ...next,
      state_version: next.state_version + 1,
      non_default: { typography, imposition: [] },
    };
    return settings;
  };
  save({
    ...layout,
    added_pages: [
      makeNewAddedPage({ id: insert.id, kind: 'epigraph', name: 'Epigraph', position: { slot: 'after_title' } }),
    ],
  });
  settings.book_pages = [
    leaf(title, 'Title'), leaf(insert, 'Epigraph'), leaf(end, 'End'),
    leaf({ kind: 'divider_page', node_id: divider.nodeId }, divider.title),
  ].map((entry) => entry.key.kind === target.kind ? { ...entry, ...page } : entry);
  const client = createMockClient({
    getVolumeSettings: async () => settings,
    updateNode: async (id, title) => {
      settings = {
        ...settings,
        book_pages: settings.book_pages?.map((entry) =>
          entry.key.kind === 'divider_page' && entry.key.node_id === id && title
            ? { ...entry, title } : entry),
      };
    },
    setTypography: async (_, patch) => save(patch),
    resetSettings: async (_, { typography = [] }) =>
      save(Object.fromEntries(typography.map((key) => [key, defaults[key as keyof LayoutSpec]]))),
    listLocalAssets: async () => ({
      fonts: [], initials: [], ornaments: ['rose', 'vine'], pages: [],
      loaded_font_families: [], quarantined_fonts: [],
    }),
    previewChapterSvg: async (_, nodeId) => ({
      ...makePreview(nodeId ?? 1), svgs: [`<svg data-version="${settings.state_version}"></svg>`],
    }),
  });
  if (refuse) vi.spyOn(client, 'setTypography').mockRejectedValueOnce(refuse === true ? new Error('session lost') : refuse);
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null, triggerDownload: vi.fn(),
  });
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  const state = store.getState();
  await state.connectClient();
  await state.importManuscript(makeFile('pages.md', '# One\n\nFirst page'));
  if (compiled) {
    await state.compileActiveVolume();
    state.switchCanvasView('edit');
  }
  state.setPageDesignTarget(target);
  await act(async () => {
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <BookPagesDialog />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    );
  });
  const queue = createReplyQueue(client);
  const calls = (name: string) => queue.calls.filter((c) => c.name === name);
  return {
    store,
    calls,
    /** Lands replies up to the first call of `name`, which stays due. */
    releaseTo: async (name: string) => {
      while (queue.nextDue() && queue.nextDue()!.name !== name) {
        await act(async () => { await queue.step(); });
      }
      expect(queue.nextDue()?.name).toBe(name);
    },
    modal: () => store.getState().activeModal,
    move: (next: PageDesignTarget) => act(async () => state.retargetPageDesign(next)),
    release: () => act(async () => { await queue.drain(); }),
    writes: () => queue.calls.filter((c) => c.name === 'setTypography' || c.name === 'updateNode'),
  };
}

describe('Book Pages saves and navigation', () => {
  it.each([
    [title, 'title-input'],
    [title, 'subtitle-input'],
    [end, 'end-title-input'],
    [insert, 'added-name'],
    [insert, 'added-text'],
    [insert, 'added-source'],
  ] as const)('keeps a newer edit to %o %s through an earlier close', async (target, name) => {
    const { modal, release, writes } = await open(target);
    const field = 'page-design-' + name;
    await edit(field, 'First');
    await click('book-pages-close');
    await edit(field, 'Second');
    await release();
    expect(modal()?.kind).toBe('pageDesign');
    expect(control(field).value).toBe('Second');
    expect(writes()).toHaveLength(1);
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(2);
    expect(modal()).toBeNull();
  });

  it.each(['book-pages-tab-placement', 'page-design-include-switch', 'book-pages-card-add:quote'])(
    'a later %s cancels a pending page selection', async (id) => {
      const { modal, release } = await open(insert);
      const opening = modal();
      await edit('page-design-added-name', 'Edition');
      await click('book-pages-card-end');
      await click(id);
      await release();
      expect(modal()).toBe(opening);
    },
  );

  it('keeps a newly opened phone picker above an earlier pending close', async () => {
    const media = window.matchMedia.bind(window);
    const phone = vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
      media(query === PHONE_LAYOUT_MEDIA_QUERY ? '(min-width: 1px)' : query),
    );
    onTestFinished(() => phone.mockRestore());
    const { modal, release, writes } = await open(title);
    const opening = modal();
    await edit('page-design-title-input', 'New title');
    await click('book-pages-close');
    await click('book-pages-phone-picker-trigger');
    await release();
    expect(modal()).toBe(opening);
    expect(writes()).toHaveLength(1);
    await click('book-pages-card-end');
    expect(modal()).toMatchObject({ kind: 'pageDesign', target: end });
  });

  it('does not move a refusal to a new visit to the same page', async () => {
    const { move, release } = await open(insert, true);
    await edit('page-design-added-name', 'First');
    await click('book-pages-close');
    await move(end);
    await move({ ...insert });
    await edit('page-design-added-name', 'Newer');
    await click('book-pages-tab-placement');
    await release();
    expect(control('book-pages-tab-placement').getAttribute('aria-selected')).toBe('true');
  });

  it('only commits a given draft once when the user changes destinations', async () => {
    const { modal, release, writes } = await open(title);
    await edit('page-design-subtitle-input', 'One');
    await click('book-pages-close');
    await click('book-pages-card-end');
    await release();
    expect(modal()).toMatchObject({ kind: 'pageDesign', target: end });
    expect(writes()).toHaveLength(1);
  });

  it.each([true, false])('saves an explicitly submitted correction once after a pending write (refused: %s)', async (refused) => {
    const { modal, release, writes } = await open(insert, refused);
    await edit('page-design-added-text', 'First');
    await click('book-pages-close');
    await edit('page-design-added-text', 'Second');
    await click('book-pages-close');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(2);
    expect(writes()[1].args[1]).toMatchObject({ added_pages: [{ text: 'Second' }] });
    expect(modal()).toBeNull();
  });

  it.each([
    [title, 'subtitle-input'],
    [title, 'author-input'],
    [end, 'end-subtitle-input'],
    [insert, 'added-name'],
    [insert, 'added-text'],
    [insert, 'added-source'],
  ] as const)('returns a current refusal to the edited field in %o %s', async (target, id) => {
    const { modal, release, writes } = await open(target, true);
    const field = 'page-design-' + id;
    await edit(field, 'First');
    await click('book-pages-close');
    await release();
    expect(document.activeElement).toBe(control(field));
    expect(control(field).value).toBe('First');
    await edit(field, 'Second');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(2);
    expect(modal()).toBeNull();
  });

  it.each(['sibling', 'retyped', 'reopened'] as const)(
    'associates a delayed reason only with the submitted edit (%s)',
    async (change) => {
      const { store, release } = await open(title, new QuireError('Rejected title', 'invalid_input', {
        range: { field: 'volume title', unit: 'characters', min: 1, max: 3, got: 5 },
      }));
      const input = 'page-design-title-input';
      const next = 'page-design-subtitle-input';
      await act(async () => control(input).focus());
      await edit(input, 'Alder');
      await act(async () => control(next).focus());
      if (change === 'sibling') {
        await edit(next, 'Birch');
      } else if (change === 'retyped') {
        await edit(input, 'Elm');
        await edit(input, 'Alder');
      } else {
        await act(async () => store.getState().setPageDesignTarget(null));
        await act(async () => store.getState().setPageDesignTarget(title));
      }
      await release();
      expect(control(input).getAttribute('aria-invalid')).toBe(change === 'sibling' ? 'true' : null);
      if (change === 'sibling') {
        expect(document.activeElement).toBe(control(next));
        expect(control(next).value).toBe('Birch');
      }
    },
  );

  it('keeps focus on the next field after blur refuses and only retries on request', async () => {
    const { modal, release, writes } = await open(insert, true);
    const first = control('page-design-added-source');
    const next = control('page-design-added-text');
    await act(async () => first.focus());
    await edit('page-design-added-source', 'First');
    await act(async () => next.focus());
    await release();
    expect(document.activeElement).toBe(next);
    await act(async () => first.focus());
    await release();
    expect(writes()).toHaveLength(1);
    await act(async () => {
      first.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    });
    await release();
    expect(writes()).toHaveLength(2);
    expect(modal()?.kind).toBe('pageDesign');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(2);
    expect(modal()).toBeNull();
  });

  it('does not reveal a stale refusal over a newer section choice', async () => {
    const { modal, release } = await open(insert, true);
    await edit('page-design-added-source', 'First');
    await click('book-pages-close');
    await click('book-pages-tab-placement');
    await release();
    expect(modal()?.kind).toBe('pageDesign');
    expect(control('book-pages-tab-placement').getAttribute('aria-selected')).toBe('true');
  });

  it('honors duplicate close requests when an edit reverts a pending refusal', async () => {
    const { modal, release, writes } = await open(insert, true);
    await edit('page-design-added-name', 'First');
    await click('book-pages-close');
    await edit('page-design-added-name', 'Epigraph');
    await click('book-pages-close');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(1);
    expect(modal()).toBeNull();
  });

  it('closes an unchanged draft without sending a write', async () => {
    const { modal, release, writes } = await open(insert);
    await edit('page-design-added-name', 'Changed');
    await edit('page-design-added-name', 'Epigraph');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(0);
    expect(modal()).toBeNull();
  });

  it('saves a change back to the opening divider title after a pending rename', async () => {
    const { modal, release, writes } = await open(divider);
    const field = 'page-design-divider-input';
    await edit(field, 'Prologue');
    await click('book-pages-close');
    await edit(field, divider.title);
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(2);
    expect(writes()[1].args[1]).toBe(divider.title);
    expect(modal()).toBeNull();
  });

  it('allows a successful divider rename to finish the requested close', async () => {
    const { modal, release, writes } = await open(divider);
    await edit('page-design-divider-input', 'Prologue');
    await click('book-pages-close');
    await release();
    expect(writes()).toHaveLength(1);
    expect(modal()).toBeNull();
  });
});

describe('the Ornament section', () => {
  const ornament: PageOrnamentPatch = { asset: 'vine', position: 'behind', opacity: 0.3 };
  const openOrnament = (
    layout: TypographyPatch = { divider_ornament: ornament }, page?: Partial<BookPageEntry>,
  ) => open({ ...divider, openTab: 'ornament' }, false, false, layout, page);
  const image = () =>
    document.querySelector<HTMLImageElement>('[data-testid="book-pages-stage-paper"] img')!.src;
  const type = (id: string, text: string) => act(async () => {
    control(id).focus();
    setInputValue(control(id), text);
    control(id).blur();
  });
  const choose = async (id: string, label: string) => {
    await click(id);
    const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((o) => o.textContent === label);
    await act(async () => option!.click());
  };

  it.each([
    [() => choose('select-divider-ornament', 'rose'), { asset: 'rose' }],
    [() => click('divider-ornament-position-above'), { position: 'above' }],
    [() => type('input-divider-ornament-height', '21'), { height_mm: 21 }],
    [() => type('input-divider-ornament-opacity', '55'), { opacity: 0.55 }],
    [() => type('input-divider-ornament-gap', '6.5'), { gap_mm: 6.5 }],
    [() => click('switch-divider-rule'), { show_rule: false }],
  ] as const)('redraws the page once for a change and keeps its last image until then (%#)', async (change, patch) => {
    const { calls, release, releaseTo } = await openOrnament();
    const before = image();
    expect(before).toMatch(/^blob:/);
    await change();
    expect(calls('setTypography').map((c) => c.args)).toEqual([[1, { divider_ornament: patch }]]);
    // The engine draws saved settings, so the page asks for its new image after the save.
    expect(calls('previewChapterSvg')).toHaveLength(0);
    expect(image()).toBe(before);
    await releaseTo('previewChapterSvg');
    expect(image()).toBe(before);
    await release();
    expect(image()).toMatch(/^blob:/);
    expect(image()).not.toBe(before);
    expect(calls('previewChapterSvg').map((c) => [c.args[1], c.args[5]])).toEqual([[1, 'divider_page']]);
  });

  it.each([
    [title, 'title', 'title_page_ornament', { title_page_asset: 'plate.png' }],
    [divider, 'divider', 'divider_ornament', { divider_page_assets: { [divider.nodeId]: 'plate.png' } }],
    [end, 'end', 'end_page_ornament', { end_page_asset: 'plate.png' }],
  ] as const)('shows the printed fallback when the artwork does not load on %s', async (target, id, role, art) => {
    const layout = { [role]: ornament, ...art };
    const show = (artwork_fallback: boolean) => open(
      { ...target, openTab: 'ornament' }, false, false, layout, { has_artwork: true, artwork_fallback },
    );
    const input = `input-${id}-ornament-height`;
    const covered = await show(false);
    expect(control(input).disabled).toBe(true);
    expect(control('page-design-ornament-reason')).toBeTruthy();
    expect(document.querySelector('[data-testid="book-pages-reset"]')).toBeNull();
    await act(async () => covered.store.getState().setPageDesignTarget(null));

    const { calls, release } = await show(true);
    expect(document.querySelector('[data-testid="page-design-ornament-reason"]')).toBeNull();
    const before = image();
    expect(before).toMatch(/^blob:/);
    await type(input, '21');
    await release();
    expect(calls('setTypography').map((c) => c.args)).toEqual([[1, { [role]: { height_mm: 21 } }]]);
    expect(image()).toMatch(/^blob:/);
    expect(image()).not.toBe(before);
  });

  it('saves a pending title, opens the ornament library, and returns to the same page and section', async () => {
    const { store, modal, release, calls } = await openOrnament();
    await click('book-pages-tab-text');
    await edit('page-design-divider-input', 'Prologue');
    await click('book-pages-tab-ornament');
    await click('book-pages-manage-ornaments');
    await release();
    expect(calls('updateNode')).toHaveLength(1);
    expect(modal()?.kind).toBe('assets');
    await act(async () => store.getState().setAssetsOpen(false));
    expect(modal()).toMatchObject({ kind: 'pageDesign', target: divider });
    expect(selected('book-pages-tab-ornament')).toBe(true);
  });

  it('shows Text on a page without an ornament and Ornament again on the divider', async () => {
    const { move } = await openOrnament();
    expect(selected('book-pages-tab-ornament')).toBe(true);
    await move(end);
    expect(selected('book-pages-tab-ornament')).toBe(true);
    await move(insert);
    expect(document.querySelector('[data-testid="book-pages-tab-ornament"]')).toBeNull();
    expect(selected('book-pages-tab-text')).toBe(true);
    await move({ ...divider });
    expect(selected('book-pages-tab-ornament')).toBe(true);
  });

  it.each([
    [title, 'title_page_ornament'], [divider, 'divider_ornament'], [end, 'end_page_ornament'],
  ] as const)('resets only %s and leaves the other page ornaments intact', async (target, role) => {
    const { store, release, calls } = await open({ ...target, openTab: 'ornament' }, false, false, {
      title_page_ornament: { ...ornament, show_rule: true },
      divider_ornament: { ...ornament, show_rule: false },
      end_page_ornament: { ...ornament, show_rule: false },
      margin_inner_mm: 21,
    });
    const before = store.getState().volumeSettings!.layout;
    const resetDone = () => control('book-pages-reset').matches(':disabled, [aria-disabled="true"]');
    expect(resetDone()).toBe(false);
    await click('book-pages-reset');
    await release();
    expect(calls('resetSettings').map((c) => c.args)).toEqual([[1, {
      typography: [role],
      imposition: [],
    }]]);
    expect(resetDone()).toBe(true);
    const { layout } = store.getState().volumeSettings!;
    expect(layout).toEqual({ ...before, [role]: makeTestVolumeSettings().layout[role] });
    await click('book-pages-tab-text');
    expect(document.querySelector('[data-testid="book-pages-reset"]')).toBeNull();
  });
});

describe('Show in Spread', () => {
  const show = 'book-pages-show-in-spread';
  const disabled = () => control(show).matches(':disabled, [aria-disabled="true"]');

  it('disables navigation while text is edited, saving or awaiting typesetting', async () => {
    const { modal, release, writes } = await open(title, false, true);
    const subtitle = 'page-design-subtitle-input';
    expect(disabled()).toBe(false);
    await edit(subtitle, 'Updated');
    expect(disabled()).toBe(true);
    await act(async () => {
      control(subtitle).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    });
    expect(disabled()).toBe(true);
    await release();
    expect(disabled()).toBe(true);
    expect(writes()).toHaveLength(1);
    expect(modal()?.kind).toBe('pageDesign');
  });

  it('distinguishes inactive pages from estimated page numbers', async () => {
    const { store } = await open(title);
    expect(disabled()).toBe(true);
    const estimated = control(show).dataset.qTip;
    const saved = store.getState().volumeSettings!;
    await act(async () => {
      store.setState({
        volumeSettings: {
          ...saved,
          book_pages: saved.book_pages?.map((page) => ({ ...page, enabled: false })),
        },
      });
    });
    expect(disabled()).toBe(true);
    expect(control(show).dataset.qTip).not.toBe(estimated);
  });

  it('uses the latest page after approving a no-op draft', async () => {
    const { modal, store, writes } = await open(title, false, true);
    await edit('page-design-subtitle-input', '  ');
    expect(disabled()).toBe(false);
    await act(async () => {
      control(show).click();
      const saved = store.getState().volumeSettings!;
      store.setState({
        volumeSettings: {
          ...saved,
          book_pages: saved.book_pages?.map((page) => ({ ...page, page: 4 })),
        },
      });
    });
    expect(writes()).toHaveLength(0);
    expect(modal()).toBeNull();
    expect(store.getState().activeSpreadPage).toBe(4);
  });

  it('keeps the dialog open if the compile expires while leaving', async () => {
    const { modal, store } = await open(title, false, true);
    await act(async () => {
      control(show).click();
      store.setState({ compileState: 'idle', diagnostics: null, compiledPdfBytes: null });
    });
    expect(modal()?.kind).toBe('pageDesign');
    expect(disabled()).toBe(true);
  });
});
