// @vitest-environment happy-dom
import { act, createElement, lazy, type ReactNode, useRef } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore, StudioStoreContext } from '@/state/studioStore';
import { createMockClient, makeEpubReport } from '@/state/store/testHarness';
import { LazyDialogSlot, QButton, QDialog, type TrackedBox } from '@/ui';
import { SAMPLE_MANIFEST } from './manifest';
import { type ChangeCue, STEPS, type TutorialSlice } from './steps';
import {
  chooseRing,
  commandRunning,
  resolveRingTarget,
  type RingModal,
  DIM_IDLE_MS,
  DIM_MS,
  ringRadius,
  useChangeCueDim,
  useRingGlide,
  useStepDim,
} from './TutorialRing';
import { TutorialProvider } from './TutorialRuntime';
import { TutorialLayer } from './TutorialStrip';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.restoreAllMocks();
});

/** Mounts into the page, where every element without `hidden` has a box. */
function mount() {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    return this.closest('[hidden]') ? new DOMRect() : new DOMRect(0, 0, 80, 32);
  });
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  return (node: ReactNode) => act(() => root.render(node));
}

const byId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);

const modal = (inside: readonly string[], confirmation: boolean, loading = false): RingModal<string> => ({
  contains: (el) => inside.includes(el),
  confirmation,
  loading,
  exit: () => 'modal-primary',
});

describe('chooseRing', () => {
  it('rings the row target while no modal is open', () => {
    expect(chooseRing('row-target', null)).toBe('row-target');
    expect(chooseRing(null, null)).toBeNull();
  });

  it("moves to a plain dialog's exit while the dialog hides the target", () => {
    const dialog = modal(['modal-primary', 'field'], false);
    expect(chooseRing('row-target', dialog)).toBe('modal-primary');
    expect(chooseRing(null, dialog)).toBe('modal-primary');
    expect(chooseRing('field', dialog)).toBe('field');
  });

  it('never rings a confirmation the row did not ask for, nor its destructive primary', () => {
    const confirm = modal(['modal-primary', 'modal-cancel'], true);
    expect(chooseRing('row-target', confirm)).toBeNull();
    expect(chooseRing(null, confirm)).toBeNull();
    // A row that asks for a control inside the confirmation still gets it.
    expect(chooseRing('modal-cancel', confirm)).toBe('modal-cancel');
  });

  it('offers no exit from a modal that is still loading, and keeps the guide beside it', () => {
    const loading = modal(['modal-primary', 'guide-next'], false, true);
    expect(chooseRing('row-target', loading)).toBeNull();
    expect(chooseRing(null, loading)).toBeNull();
    expect(chooseRing('guide-next', loading)).toBe('guide-next');
  });
});

describe('a control that is on its way is waited for, never replaced by a detour', () => {
  it('rings nothing in a cold dialog, then goes straight to its control', async () => {
    vi.useFakeTimers();
    onTestFinished(() => {
      vi.useRealTimers();
    });
    const render = mount();
    let arrive!: (module: { default: () => ReactNode }) => void;
    const Options = lazy(() => new Promise<{ default: () => ReactNode }>((resolve) => { arrive = resolve; }));
    const onClose = vi.fn();
    render(createElement(LazyDialogSlot, { title: 'Options', onClose, children: createElement(Options) }));
    const ring = () => resolveRingTarget(['field', 'section']);

    expect(byId('loading-dialog')).not.toBeNull();
    expect(ring()).toBeNull();
    // A slow load shows the dialog's header with its close button.
    act(() => vi.advanceTimersByTime(5000));
    expect(byId('loading-dialog')!.querySelector('[data-q-dialog-dismiss]')).not.toBeNull();
    expect(ring()).toBeNull();

    await act(async () => arrive({
      default: () => createElement(QDialog, {
        open: true, onOpenChange: onClose, title: 'Options', children: createElement('button', { 'data-testid': 'section' }),
      }),
    }));
    expect(byId('loading-dialog')).toBeNull();
    expect(ring()).toBe(byId('section'));
    // A dialog that has loaded without the control is a detour again.
    expect(resolveRingTarget(['elsewhere'])).toBe(document.querySelector('[data-q-dialog-dismiss]'));
  });

  it.each(['busy', 'held', 'disabled'] as const)('waits on a shown %s command and returns when it is free', (state) => {
    const render = mount();
    const ribbon = (blocked: boolean, hidden = false) => render(createElement('div', null,
      createElement('button', { 'data-testid': 'tab' }),
      createElement('div', { hidden }, createElement(QButton, { testId: 'command', [state]: blocked, children: 'Run' }))));
    const ring = () => resolveRingTarget(['command', 'tab']);

    ribbon(false);
    expect(ring()).toBe(byId('command'));
    ribbon(true);
    expect(ring()).toBeNull();
    ribbon(false);
    expect(ring()).toBe(byId('command'));
    // Collapsed or never mounted, the command is absent and its tab reveals it.
    ribbon(true, true);
    expect(ring()).toBe(byId('tab'));
    expect(resolveRingTarget(['unmounted', 'tab'])).toBe(byId('tab'));
  });

  it('prefers a free copy of a control over a waiting one', () => {
    const render = mount();
    render(createElement('div', null,
      createElement(QButton, { testId: 'save', busy: true, children: 'Save' }),
      createElement(QButton, { testId: 'save', children: 'Save' })));
    expect(resolveRingTarget(['save'])).toBe(document.querySelectorAll('[data-testid="save"]')[1]);
  });

  it('offers the exit of a dialog over a waiting control, but not of the dialog it waits in', () => {
    const render = mount();
    const page = (inside: boolean) => {
      const command = createElement(QButton, { key: 'command', testId: 'command', busy: true, children: 'Run' });
      render(createElement('div', null, !inside && command, createElement(QDialog, {
        open: true, onOpenChange: () => {}, title: 'Dialog', children: inside ? command : 'Text',
      })));
    };
    page(false);
    expect(resolveRingTarget(['command'])).toBe(document.querySelector('[data-q-dialog-dismiss]'));
    expect(resolveRingTarget(['command'], true)).toBe(document.querySelector('[data-q-dialog-dismiss]'));
    page(true);
    expect(resolveRingTarget(['command'])).toBeNull();
  });

  it('waits for an export from search to finish preparing before offering search again', () => {
    const row = STEPS.find((step) => step.id === 'export')!.rows[0];
    const idle = { compileState: 'ready', activeModal: null } as TutorialSlice;
    for (const phone of [true, false]) {
      expect(commandRunning(row, idle, { phone })).toBe(false);
      expect(commandRunning(row, { ...idle, printPreparations: 1 }, { phone })).toBe(true);
      expect(commandRunning(row, { ...idle, compileState: 'imposing' }, { phone })).toBe(true);
    }
  });

  it('does not send a phone back to the tab of a command that closed its sheet and is still running', () => {
    const row = (id: string) => STEPS.flatMap((step) => step.rows).find((r) => r.id === id)!;
    const cases = [
      ['typeset.compile', 'typeset'],
      ['impose.imposeSheets', 'impose'],
    ] as const;
    for (const [id, ribbonTab] of cases) {
      for (const compileState of ['idle', 'compiling', 'imposing', 'ready', 'error'] as const) {
        const working = compileState === 'compiling' || compileState === 'imposing';
        const slice = { ribbonTab, ribbonSheetOpen: false, compileState, activeModal: null } as TutorialSlice;
        expect(commandRunning(row(id), slice, { phone: true }), `${id} ${compileState}`).toBe(working);
        const preparing = { ...slice, printPreparations: 1 };
        expect(commandRunning(row(id), preparing, { phone: true })).toBe(true);
        expect(commandRunning(row('impose.openImposeOptions'), preparing, { phone: true })).toBe(false);
        // The open sheet and the desktop ribbon show the command itself.
        expect(commandRunning(row(id), { ...slice, ribbonSheetOpen: true }, { phone: true })).toBe(false);
        expect(commandRunning(row(id), slice, { phone: false })).toBe(false);
        // Another tab is a real detour, and a command that works meanwhile keeps its path.
        expect(commandRunning(row(id), { ...slice, ribbonTab: 'file' }, { phone: true })).toBe(false);
        expect(commandRunning(row('impose.openImposeOptions'), { ...slice, ribbonTab: 'impose' }, { phone: true })).toBe(false);
      }
    }
    const render = mount();
    render(createElement('button', { 'data-testid': 'tab' }));
    expect(resolveRingTarget(['tab'], true)).toBeNull();
    expect(resolveRingTarget(['tab'])).toBe(byId('tab'));
  });
});

describe('useRingGlide', () => {
  const box = (left: number): TrackedBox => ({ top: 10, left, width: 100, height: 30 });

  function setup() {
    const render = mount();
    const glides: { frames: Keyframe[]; progress: number | null; cancel: () => void }[] = [];
    Element.prototype.animate = function (frames) {
      const glide = { frames: frames as Keyframe[], progress: 0 as number | null, cancel: vi.fn() };
      glides.push(glide);
      return {
        cancel: glide.cancel,
        effect: { getComputedTiming: () => ({ progress: glide.progress }) },
      } as unknown as Animation;
    };
    onTestFinished(() => {
      delete (Element.prototype as Partial<Element>).animate;
    });
    const targets = new Map<string, Element>();
    function Ring({ at, target }: { at: TrackedBox | null; target: string }) {
      const ring = useRef<HTMLDivElement>(null);
      if (!targets.has(target)) targets.set(target, document.createElement('button'));
      useRingGlide(ring, at, at && target, { current: targets.get(target)! });
      return at && createElement('div', { ref: ring });
    }
    const show = (target: string, at: TrackedBox | null) => render(createElement(Ring, { at, target }));
    return { glides, show };
  }

  it('starts where the ring is drawn and leaves its end to the live box', () => {
    const { glides, show } = setup();
    show('a', box(0));
    expect(glides).toHaveLength(0);
    show('b', box(200));
    // Only a first frame: an end frame would freeze the box a moving target has already left.
    expect(glides[0].frames).toEqual([{ offset: 0, top: '10px', left: '0px', width: '100px', height: '30px' }]);

    // The target moves mid-glide: the same glide goes on.
    glides[0].progress = 0.5;
    show('b', box(300));
    expect(glides).toHaveLength(1);
    expect(glides[0].cancel).not.toHaveBeenCalled();

    // A new target mid-glide turns the ring halfway between 0 and the moved target.
    show('c', box(500));
    expect(glides).toHaveLength(2);
    expect(glides[0].cancel).toHaveBeenCalledOnce();
    expect(glides[1].frames[0].left).toBe('150px');

    // At rest, the next glide starts from the resting box.
    glides[1].progress = null;
    show('d', box(700));
    expect(glides[2].frames[0].left).toBe('500px');
  });

  it('resumes from where a ring left mid-glide, and starts fresh after a long wait', () => {
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000);
    const { glides, show } = setup();
    show('a', box(0));
    show('b', box(200));
    glides[0].progress = 0.25;
    show('b', null);
    glides[0].progress = 1;
    now.mockReturnValue(1500);
    show('c', box(400));
    expect(glides[1].frames[0].left).toBe('50px');
    glides[1].progress = null;
    show('c', null);
    now.mockReturnValue(9000);
    show('d', box(600));
    expect(glides).toHaveLength(2);
  });

  it('jumps under reduced motion', () => {
    const { glides, show } = setup();
    vi.spyOn(window, 'matchMedia').mockReturnValue({ matches: true } as MediaQueryList);
    show('a', box(0));
    show('b', box(200));
    expect(glides).toHaveLength(0);
  });
});

it('keeps guide actions accessible beside a modal and yields to every confirmation', () => {
  const host = document.createElement('div');
  host.innerHTML = `
    <section data-tutorial-guide data-q-persistent-overlay>
      <button data-tutorial-target="next"></button>
    </section>
    <button data-tutorial-target="behind"></button>
    <div role="dialog">
      <button data-q-dialog-dismiss></button>
      <button data-tutorial-target="requested"></button>
    </div>
  `;
  for (const el of host.querySelectorAll<HTMLElement>('*')) {
    el.getBoundingClientRect = () => new DOMRect(0, 0, 80, 32);
  }
  document.body.appendChild(host);
  try {
    const dialog = host.querySelector('[role="dialog"]')!;
    const close = dialog.querySelector('[data-q-dialog-dismiss]');
    expect(resolveRingTarget(['next'])).toBe(host.querySelector('section button'));
    expect(resolveRingTarget(['behind'])).toBe(close);
    for (const [attribute, value] of [['role', 'alertdialog'], ['data-q-confirm', 'true']]) {
      dialog.setAttribute(attribute, value);
      expect(resolveRingTarget(['next'])).toBeNull();
      expect(resolveRingTarget(['behind'])).toBeNull();
      expect(resolveRingTarget(['requested'])).toBe(dialog.lastElementChild);
      dialog.setAttribute('role', 'dialog');
    }
  } finally {
    host.remove();
  }
});

/** Parses `ringRadius` output back to [x, y] per corner, in CSS order. */
function corners(radius: string): [number, number][] {
  const [xs, ys = xs] = radius.split('/').map((half) => half.trim().split(/\s+/).map(Number.parseFloat));
  return xs.map((x, i) => [x, ys[i] ?? x]);
}

describe('ringRadius', () => {
  const target = { left: 100, top: 50, right: 220, bottom: 82 };
  const pad = 4;
  const ring = { left: 96, top: 46, width: 128, height: 40 };

  it('keeps every corner concentric with the target: its used radius plus the ring inset, square stays square', () => {
    // [computed radius, used x, used y] on the 120 x 32 target.
    const cases: [string, number, number][] = [
      ['0px', 0, 0],
      ['4px', 4, 4],
      ['6px', 6, 6],
      ['10px', 10, 10],
      ['16px', 16, 16],
      // A pill radius is scaled down to half the short side, as CSS does.
      ['9999px', 16, 16],
      // A percentage resolves per axis: an ellipse on a wide box.
      ['50%', 60, 16],
      ['8px 4px', 8, 4],
    ];
    for (const [value, usedX, usedY] of cases) {
      for (const [x, y] of corners(ringRadius(target, ring, [value, value, value, value]))) {
        expect(x, value).toBeCloseTo(usedX === 0 ? 0 : usedX + pad, 1);
        expect(y, value).toBeCloseTo(usedY === 0 ? 0 : usedY + pad, 1);
        // Never wider than half the ring, so the outline never pinches.
        expect(x).toBeLessThanOrEqual(ring.width / 2 + 0.01);
        expect(y).toBeLessThanOrEqual(ring.height / 2 + 0.01);
      }
    }
  });

  it('follows each corner on its own, and the inset on each side when the ring is clamped at an edge', () => {
    const mixed = corners(ringRadius(target, ring, ['8px', '0px', '2px', '12px']));
    expect(mixed).toEqual([
      [12, 12],
      [0, 0],
      [6, 6],
      [16, 16],
    ]);
    // Clamped at the left window edge: the ring starts at the target, so the left corners only
    // grow vertically.
    const clamped = { left: 100, top: 46, width: 124, height: 40 };
    expect(corners(ringRadius(target, clamped, ['8px', '8px', '8px', '8px']))[0]).toEqual([8, 12]);
  });
});

describe('useStepDim', () => {
  function setup(reduced = false) {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance'] });
    onTestFinished(() => {
      vi.useRealTimers();
    });
    vi.spyOn(window, 'matchMedia').mockImplementation((query: string) => ({
      matches: reduced && query.includes('reduce'),
      media: query,
    }) as MediaQueryList);
    const render = mount();
    const seen: { on: boolean } = { on: false };
    function Dim({ arrival, index, task }: { arrival: string; index: number; task: boolean }) {
      seen.on = useStepDim(arrival, index, task).on;
      return null;
    }
    const show = (arrival: string, index: number, task = true) =>
      render(createElement(Dim, { arrival, index, task }));
    const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
    return { seen, show, wait };
  }

  it('dims as each step begins, holds for the dim time, and dims again after the idle time', () => {
    const { seen, show, wait } = setup();
    show('run:0', 0);
    expect(seen.on).toBe(true);
    wait(DIM_MS - 10);
    expect(seen.on).toBe(true);
    wait(10);
    expect(seen.on).toBe(false);
    wait(DIM_IDLE_MS - DIM_MS + 250);
    expect(seen.on).toBe(true);
    show('run:1', 1);
    wait(DIM_MS);
    expect(seen.on).toBe(false);
    show('run:2', 2);
    expect(seen.on).toBe(true);
  });

  it('ends a dim on any input, and the idle time starts over from that input', () => {
    const { seen, show, wait } = setup();
    show('run:0', 0);
    act(() => window.dispatchEvent(new Event('keydown')));
    expect(seen.on).toBe(false);
    wait(DIM_IDLE_MS - 500);
    act(() => window.dispatchEvent(new Event('pointerdown')));
    wait(DIM_IDLE_MS - 500);
    expect(seen.on).toBe(false);
    wait(750);
    expect(seen.on).toBe(true);
  });

  it('never dims on Back, on a finished step, or with reduced motion', () => {
    const back = setup();
    back.show('run:3', 3);
    back.wait(DIM_MS);
    back.show('run:2', 2);
    expect(back.seen.on).toBe(false);
    back.show('run:4', 4, false);
    expect(back.seen.on).toBe(false);
    back.wait(DIM_IDLE_MS + 500);
    expect(back.seen.on).toBe(false);

    const still = setup(true);
    still.show('run:0', 0);
    still.wait(DIM_IDLE_MS + 500);
    expect(still.seen.on).toBe(false);
  });
});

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
    const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
    return { seen, show, wait };
  }

  it('spotlights a newly arrived change mark and its note for DIM_MS, ends on input, and skips reduced motion', () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    // Navigating from an earlier step with no cues to a step where a cue arrives must still dim.
    show('run:0', []);
    show('run:2', [CUE]);
    wait(20);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    wait(DIM_MS - 20);
    expect(seen.on).toBe(true);
    wait(20);
    expect(seen.on).toBe(false);

    show('run:2:again', [CUE]);
    wait(20);
    expect(seen.on).toBe(true);
    act(() => window.dispatchEvent(new Event('pointerdown')));
    expect(seen.on).toBe(false);

    const still = setup(true);
    still.show('run:2:reduced', [CUE]);
    still.wait(40);
    expect(still.seen.on).toBe(false);
  });

  it('never dims or marks seen while a modal dialog covers the canvas, and dims once it closes', () => {
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    dialog.getBoundingClientRect = () => new DOMRect(0, 0, 390, 844);
    document.body.append(dialog);
    onTestFinished(() => dialog.remove());
    mountCueDom(CUE.key);

    const { seen, show, wait } = setup();
    show('run:modal', [CUE]);
    wait(40);
    expect(seen.on).toBe(false);
    expect(seen.count).toBe(0);

    // Closing the sheet reveals the unseen cue and starts its spotlight.
    dialog.remove();
    wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    expect(seen.count).toBe(1);
  });

  it('merges a second cue arriving during an active dim without dropping the first or restarting the fade', () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:spread', [CUE, CUE_B]);
    wait(20);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(2);
    const firstCount = seen.count;

    // Facing page paints on a later frame while the first dim is still live.
    mountCueDom(CUE_B.key, new DOMRect(520, 200, 300, 120), new DOMRect(520, 328, 220, 40));
    wait(40);
    expect(seen.on).toBe(true);
    expect(seen.holes).toBe(4);
    expect(seen.count).toBe(firstCount);
  });

  it('permanently ends an active dim when interrupted without input instead of replaying it later', () => {
    mountCueDom(CUE.key);
    const { seen, show, wait } = setup();
    show('run:interrupt', [CUE], true);
    wait(20);
    expect(seen.on).toBe(true);

    // Another dim (e.g. step idle or agent-driven locate) disables the cue dim without input.
    show('run:interrupt', [CUE], false);
    expect(seen.on).toBe(false);

    // When the interrupting dim finishes, the old cue dim must not replay.
    show('run:interrupt', [CUE], true);
    wait(40);
    expect(seen.on).toBe(false);
  });

  it('skips dimming a cue that arrives off-screen or barely clipped and marks it seen so later scrolling does not dim', () => {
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
    wait(40);
    expect(seen.on).toBe(false);

    // Learner pans the cue into full view later: it must stay quiet.
    markRect = new DOMRect(100, 200, 400, 120);
    noteRect = new DOMRect(220, 328, 280, 40);
    act(() => window.dispatchEvent(new Event('scroll')));
    wait(40);
    expect(seen.on).toBe(false);
  });

  it('observes only childList while waiting for unseen cues and tracks layout transitions once active', () => {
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
    wait(20);
    expect(widths.at(-1)).toBe(280);
    noteWidth = 340;
    act(() => note.dispatchEvent(new Event('transitionend', { bubbles: true })));
    wait(20);
    expect(widths.at(-1)).toBe(340);
    expect(seen.on).toBe(true);
  });
});

describe('the ring on an equal control', () => {
  it('leaves an equal of the task with the task, once the ring moves to Next', async () => {
    const render = mount();
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client, localStorage: null, sessionStorage: null });
    onTestFinished(() => handle.dispose());
    const { store } = handle;
    await store.getState().connectClient();
    const settings = await client.getVolumeSettings(1);
    const imposition = { ...settings.imposition, sewing_marks: { ...settings.imposition.sewing_marks, mode: SAMPLE_MANIFEST.expected.sewingMode } };
    const compiled = await client.compileBook(1);
    store.setState({
      structure: makeEpubReport(), tutorialBookOpen: true, volumeSettings: { ...settings, imposition },
      compileState: 'ready', diagnostics: compiled.diagnostics, ribbonTab: 'impose',
      activeModal: { kind: 'imposeOptions' }, tutorialStep: STEPS.findIndex((step) => step.id === 'impose'),
    });
    // Both copies share one box here; the canvas copy is the one on top.
    const fromPoint = document.elementFromPoint;
    document.elementFromPoint = () => byId('btn-impose-from-canvas');
    onTestFinished(() => {
      document.elementFromPoint = fromPoint;
    });
    const frames = async () => {
      for (let i = 0; i < 4; i += 1) await act(() => new Promise((done) => window.requestAnimationFrame(() => done(null))));
    };
    const page = createElement(TutorialProvider, null,
      createElement('button', { 'data-testid': 'ribbon-impose-view' }, 'Impose Sheets'),
      createElement('button', { 'data-testid': 'btn-impose-from-canvas' }, 'Impose Sheets'),
      createElement(TutorialLayer));
    await render(createElement(I18nProvider, {
      initialLocale: 'en',
      children: createElement(StudioStoreContext.Provider, { value: store }, page),
    }));
    await frames();
    act(() => store.setState({ activeModal: null }));
    await frames();
    expect(byId('tutorial-ring-equal')).not.toBeNull();

    // A jump to a step whose result shows: the ring moves to Next, and the equal leaves with the task.
    await act(async () => store.setState({ tutorialStep: STEPS.findIndex((step) => step.id === 'spreads') }));
    await frames();
    act(() => store.setState({ activeSpreadPage: 2 }));
    await frames();
    expect(byId('tutorial-ring-equal')).toBeNull();
  });
});
