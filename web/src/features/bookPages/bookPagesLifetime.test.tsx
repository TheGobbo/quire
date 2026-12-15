// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { type BookPageEntry, QuireError } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticTypography } from '@/state/store/helpers';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, createReplyQueue, makeFile, setInputValue } from '@/state/store/testHarness';
import { type PageDesignTarget, StudioStoreContext } from '@/state/studioStore';
import { PHONE_LAYOUT_MEDIA_QUERY } from '@/ui';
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

const title = { kind: 'title_page' } as const;
const end = { kind: 'end_page' } as const;
const insert = { kind: 'added_page', id: 'quote' } as const;
const divider = { kind: 'divider_page', nodeId: 1, title: 'Part I' } as const;
const leaf = (key: BookPageEntry['key'], name: string): BookPageEntry => ({
  key, title: name, enabled: true, level: 0, has_artwork: false, chapters_after: 0,
  exact: true, page: 1, facing: 'none',
});

async function open(target: PageDesignTarget, refuse: boolean | QuireError = false, compiled = false) {
  let settings = makeTestVolumeSettings();
  settings.layout.added_pages = [
    makeNewAddedPage({ id: insert.id, kind: 'epigraph', name: 'Epigraph', position: { slot: 'after_title' } }),
  ];
  settings.book_pages = [
    leaf(title, 'Title'), leaf(insert, 'Epigraph'), leaf(end, 'End'),
    leaf({ kind: 'divider_page', node_id: divider.nodeId }, divider.title),
  ];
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
    setTypography: async (_, patch) => {
      settings = applyOptimisticTypography(settings, patch);
      return settings;
    },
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
  return {
    store,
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
