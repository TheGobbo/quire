// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile, setInputValue } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { OrganizeDialog } from './OrganizeDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount() {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client, localStorage: null, sessionStorage: null,
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# One\n\nText.\n\n# Two\n\nMore.'));
  store.getState().setOrganizeOpen(true);
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}><OrganizeDialog /></StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  const get = (id: string) => document.querySelector<HTMLElement>('[data-testid="' + id + '"]');
  const click = (id: string) => act(async () => get(id)!.click());
  return { store, client, click, get };
}

it.each([0, 2])('a part with %i blocks keeps its divider and offers print only for its own text', async (count) => {
  const { store, get, click } = await mount();
  const report = store.getState().structure!;
  const [first, second] = report.tree;
  const part = { ...first, kind: 'part' as const, block_count: count, children: [second] };
  await act(async () => store.setState({ structure: { ...report, tree: [part] } }));
  expect(get('organize-divider-1')).not.toBeNull();
  expect(get('organize-ungroup-1')).not.toBeNull();
  expect(Boolean(get('organize-print-1'))).toBe(count > 0);
  expect(Boolean(get('organize-open-1'))).toBe(count > 0);
  await click('organize-check-1');
  expect(get('organize-exclude')!.matches(':disabled, [aria-disabled=true]')).toBe(count === 0);
});

it.each(['accepted', 'refused', 'project changed'])('a delayed bulk reply clears only the accepted selection (%s)', async (result) => {
  const { store, click, get } = await mount();
  let finish!: (ok: boolean) => void;
  const write = vi.fn(() => new Promise<boolean>((resolve) => { finish = resolve; }));
  store.setState({ setNodeExcluded: write });
  await click('organize-check-1');
  await click('organize-exclude');
  expect(write).toHaveBeenCalledExactlyOnceWith([1], true, store.getState().structure!.state_version);
  expect(get('organize-close')!.matches(':disabled, [aria-disabled=true]')).toBe(true);
  if (result === 'project changed') await act(async () => store.setState((s) => ({ projectGen: s.projectGen + 1 })));
  await act(async () => finish(result !== 'refused'));
  expect(Boolean(get('organize-clear'))).toBe(result !== 'accepted');
});

it('blank blur reverts the title, and moving to Close leaves a rename for the discard guard', async () => {
  const { get, click, client } = await mount();
  const rename = async (title: string) => {
    await click('organize-title-1');
    await act(async () => setInputValue(get('organize-input-1') as HTMLInputElement, title));
  };
  await rename(' ');
  await act(async () => get('organize-input-1')!.blur());
  expect(get('organize-input-1')).toBeNull();
  await rename('New title');
  await act(async () => get('organize-close')!.focus());
  await click('organize-close');
  expect(get('dialog-dirty-guard')).not.toBeNull();
  expect(client.updateNode).not.toHaveBeenCalled();
});

it('collapsing retains selected leaves, and a hidden anchor cannot extend a range', async () => {
  const { store, get, click } = await mount();
  const report = store.getState().structure!;
  const [one, two] = report.tree;
  const part = { ...one, id: 3, title: 'Spring', kind: 'part' as const, block_count: 0, children: [one, two] };
  await act(async () => store.setState({ structure: { ...report, tree: [part, { ...two, id: 4 }, { ...two, id: 5 }] } }));
  const shift = (id: number) => act(async () => {
    get('organize-check-' + id)!.dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }));
  });
  await click('organize-check-1');
  await shift(2);
  expect(get('organize-group')!.textContent).toContain('Group Selected…');
  await click('organize-toggle-3');
  expect(get('organize-check-2')).toBeNull();
  expect(get('organize-group')!.matches(':disabled, [aria-disabled=true]')).toBe(false);
  await shift(5);
  expect(get('organize-check-4')!.getAttribute('aria-checked')).toBe('false');
  await click('organize-toggle-3');
  for (const id of [1, 2, 5]) expect(get('organize-check-' + id)!.getAttribute('aria-checked')).toBe('true');
  await click('organize-clear');
  await shift(1);
  expect(get('organize-check-2')!.getAttribute('aria-checked')).toBe('false');
  await act(async () => setInputValue(get('organize-search') as HTMLInputElement, 'Spring'));
  await act(async () => setInputValue(get('organize-search') as HTMLInputElement, ''));
  await shift(5);
  expect(get('organize-check-2')!.getAttribute('aria-checked')).toBe('false');
});

it('insets row dividers past continuing ancestor rails and resets at container boundaries', async () => {
  const { store, get } = await mount();
  const report = store.getState().structure!;
  const [one, two] = report.tree;
  const inner = { ...one, id: 6, title: 'Inner', kind: 'part' as const, block_count: 0, children: [one, two] };
  const outer = { ...one, id: 5, title: 'Outer', kind: 'volume' as const, block_count: 0, children: [inner, { ...two, id: 7 }] };
  await act(async () => store.setState({ structure: { ...report, tree: [outer, { ...two, id: 8 }] } }));
  expect(get('organize-row-5')!.getAttribute('data-divider-depth')).toBeNull();
  expect(get('organize-row-6')!.getAttribute('data-divider-depth')).toBe('1');
  expect(get('organize-row-1')!.getAttribute('data-divider-depth')).toBe('2');
  expect(get('organize-row-2')!.getAttribute('data-divider-depth')).toBe('1');
  expect(get('organize-row-7')!.getAttribute('data-divider-depth')).toBeNull();
  expect(get('organize-row-8')!.getAttribute('data-divider-depth')).toBeNull();
});
