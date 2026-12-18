// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { DIM_MS, useChangeCueDim } from './changeCueDim';
import type { ChangeCue } from './steps';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.restoreAllMocks();
});

function mount() {
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  return (node: ReactNode) => act(() => root.render(node));
}

describe('useChangeCueDim', () => {
  const CUE: ChangeCue = { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: 1, block: 1 } };
  const CUE_B: ChangeCue = { key: 'folio', kind: 'folio', mode: 'here', anchor: { page: 2 } };

  function mountCueDom(
    key: string,
    markRect = new DOMRect(100, 200, 400, 120),
    noteRect = new DOMRect(220, 328, 280, 40),
  ) {
    const mark = document.createElement('span');
    mark.setAttribute('data-change-cue', key);
    mark.getBoundingClientRect = () => markRect;
    const note = document.createElement('div');
    note.setAttribute('data-change-note', '');
    note.getBoundingClientRect = () => noteRect;
    mark.append(note);
    document.body.append(mark);
    onTestFinished(() => mark.remove());
    return { mark, note };
  }

  function setup(reduced = false) {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'requestAnimationFrame', 'cancelAnimationFrame'] });
    onTestFinished(() => { vi.useRealTimers(); });
    vi.spyOn(window, 'matchMedia').mockImplementation((query: string) => ({
      matches: reduced && query.includes('reduce'),
      media: query,
    }) as MediaQueryList);
    const render = mount();
    const seen = { on: false, holes: 0, count: 0 };
    function Host({ visit, cues, enabled = true }: { visit: string; cues: readonly ChangeCue[]; enabled?: boolean }) {
      const dim = useChangeCueDim(visit, cues, enabled);
      seen.on = dim.on;
      seen.holes = dim.holes.length;
      seen.count = dim.count;
      return null;
    }
    const show = (visit: string, cues: readonly ChangeCue[], enabled = true) =>
      render(createElement(Host, { visit, cues, enabled }));
    const wait = async (ms: number) => {
      await Promise.resolve();
      act(() => vi.advanceTimersByTime(ms));
    };
    return { seen, show, wait };
  }

  it('spotlights a newly arrived change mark and its note for DIM_MS, ends on input, and skips reduced motion', async () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    // Navigating from an earlier step with no cues to a step where a cue arrives must still dim.
    show('run:0', []);
    show('run:2', [CUE]);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    await wait(DIM_MS - 20);
    expect(seen.on).toBe(true);
    await wait(20);
    expect(seen.on).toBe(false);

    show('run:2:again', [CUE]);
    await wait(20);
    expect(seen.on).toBe(true);
    act(() => window.dispatchEvent(new Event('pointerdown')));
    expect(seen.on).toBe(false);

    const still = setup(true);
    still.show('run:2:reduced', [CUE]);
    await still.wait(40);
    expect(still.seen.on).toBe(false);
  });

  it('never dims or marks seen while a modal dialog covers the canvas, and dims once it closes', async () => {
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    dialog.getBoundingClientRect = () => new DOMRect(0, 0, 390, 844);
    document.body.append(dialog);
    onTestFinished(() => dialog.remove());
    mountCueDom(CUE.key);

    const { seen, show, wait } = setup();
    show('run:modal', [CUE]);
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(0);

    // Closing the sheet reveals the unseen cue and starts its spotlight.
    dialog.remove();
    await wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    expect(seen.count).toBe(1);
  });

  it('never dims or marks seen while a non-modal QSheet covers the canvas, and dims once it closes', async () => {
    const sheet = document.createElement('section');
    sheet.setAttribute('role', 'region');
    sheet.setAttribute('data-q-sheet', 'auto');
    sheet.getBoundingClientRect = () => new DOMRect(0, 400, 390, 444);
    document.body.append(sheet);
    onTestFinished(() => sheet.remove());
    mountCueDom(CUE.key);

    const { seen, show, wait } = setup();
    show('run:sheet', [CUE]);
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(0);

    sheet.remove();
    await wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    expect(seen.count).toBe(1);
  });

  it('ends a live cue dim when a dialog opens and preserves an unseen cue that arrives under it', async () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:live-dialog', [CUE, CUE_B]);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    expect(seen.count).toBe(1);

    // A dialog opening mid-dim ends the live spotlight without replaying the already-shown cue later.
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    dialog.getBoundingClientRect = () => new DOMRect(0, 0, 390, 844);
    document.body.append(dialog);
    onTestFinished(() => dialog.remove());
    await wait(40);
    expect(seen.on).toBe(false);

    // A second cue mounting under the open dialog stays unseen instead of being lost.
    mountCueDom(CUE_B.key, new DOMRect(520, 200, 300, 120), new DOMRect(520, 328, 220, 40));
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(1);

    // Closing the dialog spotlights the unseen cue alone.
    dialog.remove();
    await wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    expect(seen.count).toBe(2);
  });

  it('merges a second cue arriving during an active dim without dropping the first or restarting the fade', async () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:spread', [CUE, CUE_B]);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    const firstCount = seen.count;

    // Facing page paints on a later frame while the first dim is still live.
    mountCueDom(CUE_B.key, new DOMRect(520, 200, 300, 120), new DOMRect(520, 328, 220, 40));
    await wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(4);
    expect(seen.count).toBe(firstCount);
  });

  it('permanently ends an active dim when interrupted without input instead of replaying it later', async () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:interrupt', [CUE], true);
    await wait(20);
    expect(seen.on).toBe(true);

    // Another dim (e.g. step idle or agent-driven locate) disables the cue dim without input.
    show('run:interrupt', [CUE], false);
    expect(seen.on).toBe(false);

    // When the interrupting dim finishes, the old cue dim must not replay.
    show('run:interrupt', [CUE], true);
    await wait(40);
    expect(seen.on).toBe(false);
  });

  it('resets an active dim and seen cues when arrivalKey changes on a step change', async () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:step-1', [CUE]);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.count).toBe(1);

    // Leaving for a step with no cues immediately drops the live dim.
    show('run:step-2', []);
    expect(seen.on).toBe(false);

    // Arriving on a new visit clears seen keys so the same cue spotlights fresh.
    show('run:step-3', [CUE]);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.count).toBe(2);

    // Changing arrivalKey directly while a dim is live resets it before re-measuring the new visit.
    show('run:step-4', [CUE]);
    expect(seen.on).toBe(false);
    await wait(20);
    expect(seen.on).toBe(true);
    expect(seen.count).toBe(3);
  });

  it('skips dimming a cue that arrives off-screen or barely clipped and marks it seen so later scrolling does not dim', async () => {
    // Only a 4 px sliver of a 40 px note is inside the viewport on arrival.
    const bottom = window.innerHeight;
    let markRect = new DOMRect(100, bottom - 4, 400, 120);
    let noteRect = new DOMRect(220, bottom - 4, 280, 40);
    const mark = document.createElement('span');
    mark.setAttribute('data-change-cue', CUE.key);
    mark.getBoundingClientRect = () => markRect;
    const note = document.createElement('div');
    note.setAttribute('data-change-note', '');
    note.getBoundingClientRect = () => noteRect;
    mark.append(note);
    document.body.append(mark);
    onTestFinished(() => mark.remove());

    const { seen, show, wait } = setup();
    show('run:offscreen', [CUE]);
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(0);

    // Learner pans the cue into full view later; force a measure via DOM mutation + re-render
    // to prove the cue was already marked seen rather than merely unmeasured on scroll.
    markRect = new DOMRect(100, 200, 400, 120);
    noteRect = new DOMRect(220, 328, 280, 40);
    const nudge = document.createElement('div');
    document.body.append(nudge);
    onTestFinished(() => nudge.remove());
    show('run:offscreen', [CUE]);
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(0);
  });

  it('applies the markFloor visibility threshold to tall marks', async () => {
    const vh = window.innerHeight;
    const markW = Math.min(300, window.innerWidth - 120);
    const markH = Math.ceil(vh * 1.6);
    const noteRect = new DOMRect(120, 80, 220, 40);

    // Visible height is ~45% of vh (fraction ~0.28: below 0.75, above markFloor 0.25) -> dims.
    const passVisible = Math.ceil(vh * 0.45);
    mountCueDom(CUE.key, new DOMRect(60, -(markH - passVisible), markW, markH), noteRect);

    // Visible height is ~20% of vh (fraction ~0.125: below markFloor 0.25) -> stays quiet even with full note.
    const failVisible = Math.floor(vh * 0.2);
    mountCueDom(CUE_B.key, new DOMRect(60, -(markH - failVisible), markW, markH), noteRect);

    const { seen, show, wait } = setup();
    show('run:tall-pass', [CUE]);
    await wait(40);
    expect(seen.on).toBe(true);
    expect(seen.count).toBe(1);

    show('run:tall-fail', [CUE_B]);
    await wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(1);
  });

  it('observes only childList while waiting for unseen cues and tracks layout transitions once active', async () => {
    const observe = vi.spyOn(MutationObserver.prototype, 'observe');
    const { seen, show, wait } = setup();
    // Waiting for a cue that has not mounted yet: childList-only observer, no attributes.
    show('run:wait-only', [CUE]);
    const waitCalls = observe.mock.calls.filter(([, opts]) => opts?.childList);
    expect(waitCalls.length).toBeGreaterThan(0);
    for (const [, opts] of waitCalls) expect(opts?.attributes).toBeFalsy();

    // Once mounted, the dim turns on and updates its hole when the note reflows on transitionend.
    let noteWidth = 280;
    const mark = document.createElement('span');
    mark.setAttribute('data-change-cue', CUE.key);
    mark.getBoundingClientRect = () => new DOMRect(100, 200, 400, 120);
    const note = document.createElement('div');
    note.setAttribute('data-change-note', '');
    note.getBoundingClientRect = () => new DOMRect(220, 328, noteWidth, 40);
    mark.append(note);
    document.body.append(mark);
    onTestFinished(() => mark.remove());

    const widths: number[] = [];
    const render = mount();
    function Capture() {
      const dim = useChangeCueDim('run:reflow', [CUE], true);
      if (dim.holes[1]) widths.push(dim.holes[1].width);
      return null;
    }
    render(createElement(Capture));
    await wait(20);
    expect(widths.at(-1)).toBe(280);
    noteWidth = 340;
    act(() => note.dispatchEvent(new Event('transitionend', { bubbles: true })));
    await wait(20);
    expect(widths.at(-1)).toBe(340);
    expect(seen.on).toBe(true);
  });
});
