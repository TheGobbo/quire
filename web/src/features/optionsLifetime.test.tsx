// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, createReplyQueue, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './bookOptions/BookOptionsDialog';
import { SignaturesDialog } from './signatures/SignaturesDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const routes = [
  {
    parent: 'bookOptions', child: 'assets', section: 'openings', next: 'heads',
    field: 'input-scene-break-glyph', value: '***', preview: 'book-preview-toc',
    leave: 'book-options-open-assets', prefix: 'book-options',
  },
  {
    parent: 'bookOptions', child: 'pageDesign', section: 'pages', next: 'heads',
    field: 'input-toc-title', value: 'Chapters', preview: 'book-preview-body',
    leave: 'book-options-customize-pages', prefix: 'book-options',
  },
] as const;

/** The Signatures dialog hands off to nothing: its rows leave it for the sheet in the canvas. */
const signatures = {
  parent: 'signatures', section: 'gatherings', field: 'input-page-range', value: '1-8', prefix: 'signatures',
} as const;

function control(id: string) {
  const element = document.querySelector<HTMLInputElement>(`[data-testid="${id}"]`);
  if (!element) throw new Error(`Missing control ${id}`);
  return element;
}

const click = (id: string) => act(async () => control(id).click());
const edit = (id: string, value: string) => act(async () => setInputValue(control(id), value));

async function open(route: (typeof routes)[number] | typeof signatures, refuse = false) {
  const book = route.parent === 'bookOptions';
  const client = createMockClient();
  const write = book ? 'setTypography' : 'setImposition';
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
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
  await state.importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  if (book) await state.updateTypography({ toc: { enabled: true } });
  const show = () => book ? state.setBookOptionsOpen(true) : state.setSignaturesDialogOpen(true);
  const modal = () => store.getState().activeModal;
  show();
  await act(async () => {
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          {book ? <BookOptionsDialog fontFamilies={[]} /> : <SignaturesDialog />}
        </StudioStoreContext.Provider>
      </I18nProvider>,
    );
  });
  if (book) await click('options-section-' + route.section);
  if (refuse) vi.spyOn(client, write).mockRejectedValueOnce(new Error('session lost'));
  const queue = createReplyQueue(client);
  const writes = () => queue.calls.filter((call) => call.name === write);
  const release = () => act(async () => { await queue.drain(); });
  await edit(route.field, route.value);
  return { modal, writes, release, show, close: route.prefix + '-close' };
}

describe.each(routes)('draft ownership on the way to $child', (route) => {
  it('leaves once for the last request and shares the unchanged write', async () => {
    const { modal, writes, release, close } = await open(route);
    await click(close);
    await click(route.leave);
    await click(close);
    expect(modal()?.kind).toBe(route.parent);
    expect(writes()).toHaveLength(1);
    await release();
    expect(modal()).toBeNull();
    expect(writes()).toHaveLength(1);
  });

  it.each([false, true])('shares the reply on explicit resubmission (refused %s)', async (refuse) => {
    const { modal, writes, release, close } = await open(route, refuse);
    await click(close);
    await edit(route.field, route.value.slice(0, -1));
    await edit(route.field, route.value);
    await click(route.leave);
    await release();
    expect(writes()).toHaveLength(1);
    expect(modal()?.kind).toBe(refuse ? route.parent : route.child);
    if (refuse) expect(control(route.field).getAttribute('aria-invalid')).toBe('true');
  });

  it.each([false, true])('keeps a retyped draft until resubmission (refused %s)', async (refuse) => {
    const { modal, release, close } = await open(route, refuse);
    await click(close);
    await edit(route.field, route.value.slice(0, -1));
    await edit(route.field, route.value);
    await release();
    expect(modal()?.kind).toBe(route.parent);
    expect(control(route.field).value).toBe(route.value);
    expect(control(route.field).getAttribute('aria-invalid')).not.toBe('true');
  });

  it('never shares a pending write across dialog openings', async () => {
    const { modal, writes, release, show, close } = await open(route, true);
    await click(close);
    await act(async () => show());
    await click(route.leave);
    await release();
    expect(writes()).toHaveLength(2);
    expect(modal()?.kind).toBe(route.child);
  });

  it('does not carry a navigation request into a later opening', async () => {
    const { modal, release, close, show } = await open(route);
    await click(route.leave);
    await click(route.prefix + '-reset');
    await click(close);
    // The reset waits for the write already sent, and Close for the reset; neither leaves.
    expect(modal()?.kind).toBe(route.parent);
    await release();
    expect(modal()).toBeNull();
    await act(async () => show());
    await click('options-section-' + route.next);
    const reopened = modal();
    await release();
    expect(modal()).toBe(reopened);
    expect(control('options-section-' + route.next).getAttribute('aria-selected')).toBe('true');
  });

  it('keeps a newer preview choice even while the submitted text is unchanged', async () => {
    const { modal, release } = await open(route);
    await click(route.leave);
    await click(route.preview);
    await release();
    expect(modal()?.kind).toBe(route.parent);
  });

  it('does not follow a stale request after a section change', async () => {
    const { modal, release } = await open(route);
    await click(route.leave);
    await click('options-section-' + route.next);
    await release();
    expect(modal()?.kind).toBe(route.parent);
    expect(control('options-section-' + route.next).getAttribute('aria-selected')).toBe('true');
  });

  it('requires a deliberate choice after a current refusal', async () => {
    const { modal, release } = await open(route, true);
    await click(route.leave);
    await release();
    expect(modal()?.kind).toBe(route.parent);
    expect(control(route.field).value).toBe(route.value);
    expect(control(route.field).getAttribute('aria-invalid')).toBe('true');
  });

  it('keeps editing in a new opening even if a held write fails', async () => {
    const { modal, show, release } = await open(route, true);
    await click(route.leave);
    await act(async () => show());
    const reopened = modal();
    await release();
    expect(modal()).toBe(reopened);
    expect(document.querySelector('[data-testid="dialog-dirty-guard"]')).toBeNull();
    expect(control(route.field).getAttribute('aria-invalid')).not.toBe('true');
  });

  it('allows a deliberate handoff when the submitted draft is still current', async () => {
    const { modal, release, writes } = await open(route);
    await click(route.leave);
    expect(modal()?.kind).toBe(route.parent);
    await release();
    expect(modal()?.kind).toBe(route.child);
    expect(writes()).toHaveLength(1);
  });
});

it.each([
  { route: signatures, other: 'input-custom-signatures', text: '2, 1' },
  { route: signatures, other: 'input-custom-signatures', text: '2, x' },
  { route: routes[0], other: 'input-toc-title', text: 'New contents' },
])('preserves a new $other draft "$text" while Close is pending', async ({ route, other, text }) => {
  const { modal, release, close, writes } = await open(route);
  await click(close);
  if (route.parent === 'bookOptions') await click('options-section-pages');
  await edit(other, text);
  await release();
  expect(modal()?.kind).toBe(route.parent);
  expect(control(other).value).toBe(text);
  expect(writes()).toHaveLength(1);
});

it('keeps a newer field visible when a previous section reports a refusal', async () => {
  const { modal, release } = await open(routes[0], true);
  await click(routes[0].leave);
  await click('options-section-pages');
  await edit('input-toc-title', 'Still typing');
  await release();
  expect(modal()?.kind).toBe('bookOptions');
  expect(control('input-toc-title').value).toBe('Still typing');
});

describe('a Signatures row that leaves for its sheet', () => {
  // The rows are on the map; the user turns to it as they would.
  const jumpFromMap = async () => {
    await click('signatures-view-map');
    await click('sig-dialog-jump-1');
  };

  it('leaves once the draft it saved first is current', async () => {
    const { modal, writes, release } = await open(signatures);
    await jumpFromMap();
    expect(modal()?.kind).toBe('signatures');
    expect(writes()).toHaveLength(1);
    await release();
    expect(modal()).toBeNull();
    expect(writes()).toHaveLength(1);
  });

  it('asks before discarding a refused draft, and leaves only on Discard', async () => {
    const { modal, release } = await open(signatures, true);
    await jumpFromMap();
    await release();
    expect(modal()?.kind).toBe('signatures');
    expect(control(signatures.field).getAttribute('aria-invalid')).toBe('true');
    await click('dialog-dirty-discard');
    expect(modal()).toBeNull();
  });

  it('stays for a newer edit made while the draft was saving', async () => {
    const { modal, release } = await open(signatures);
    await jumpFromMap();
    await edit('input-custom-signatures', '2, 1');
    await release();
    expect(modal()?.kind).toBe('signatures');
    expect(control('input-custom-signatures').value).toBe('2, 1');
  });
});
