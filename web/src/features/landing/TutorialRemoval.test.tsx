// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { TutorialProgress } from '@/features/tutorial/progress';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { StudioStoreContext, useStudioSelector } from '@/state/studioStore';
import { TutorialRemoval } from './TutorialRemoval';
import { TutorialRemovalDialog } from './TutorialRemovalDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ACTIVE: TutorialProgress = { v: 1, bookId: 'sample', step: 1, total: 7, status: 'active', updatedAt: 1 };
const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);

function Shell({ intro }: { intro: boolean }) {
  const modal = useStudioSelector((s) => s.activeModal);
  return (
    <>
      <TutorialRemoval intro={intro} />
      {modal?.kind === 'tutorialRemove' && <TutorialRemovalDialog />}
    </>
  );
}

describe('TutorialRemoval', () => {
  let handle: ReturnType<typeof createStudioStore>;
  let unmount: () => void;
  const removeTutorial = vi.fn<() => Promise<boolean>>();
  const render = (intro: boolean) => {
    const container = document.body.appendChild(document.createElement('div'));
    const root = createRoot(container);
    act(() => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={handle.store}><Shell intro={intro} /></StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    unmount = () => act(() => root.unmount());
  };
  beforeEach(() => {
    removeTutorial.mockReset();
    handle = createStudioStore({ localStorage: null, sessionStorage: null });
    handle.store.setState({ tutorialProgress: ACTIVE, removeTutorial });
  });
  afterEach(() => {
    unmount();
    handle.dispose();
    document.body.innerHTML = '';
  });

  it.each([
    ['welcome-tutorial-remove', false],
    ['tutorial-cancel', true],
  ])('%s removes only after the confirmation, which holds until the removal ends', async (trigger, intro) => {
    render(intro);
    await act(async () => byId(trigger)!.click());
    expect(byId('tutorial-remove-dialog')?.textContent).toContain('Remove tutorial?');
    expect(removeTutorial).not.toHaveBeenCalled();

    let finish!: (removed: boolean) => void;
    removeTutorial.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const confirm = byId('confirm-remove-tutorial')!;
    await act(async () => { confirm.click(); });
    await act(async () => { confirm.click(); });
    expect(removeTutorial).toHaveBeenCalledTimes(1);
    expect(byId('tutorial-remove-dialog')).not.toBeNull();
    await act(async () => finish(false));
    expect(handle.store.getState().activeModal?.kind).toBe('tutorialRemove');
    expect(confirm.hasAttribute('disabled')).toBe(false);
    removeTutorial.mockResolvedValueOnce(true);
    await act(async () => { confirm.click(); });
    expect(handle.store.getState().activeModal).toBeNull();
    expect(byId(trigger)).not.toBeNull();
  });

  it('is absent unless a tutorial is in progress', () => {
    handle.store.setState({ tutorialProgress: { ...ACTIVE, status: 'done' } });
    render(false);
    expect(byId('welcome-tutorial-remove')).toBeNull();
  });
});
