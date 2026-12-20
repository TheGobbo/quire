// @vitest-environment happy-dom
import type { PDFDocumentProxy } from 'pdfjs-dist';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PdfPageCanvas } from '@/features/canvas/PdfPageCanvas';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ChangeAnnouncer, type ChangeCuesValue, ChangeCuesContext, ChangeMarks, NO_CHANGE_CUES, clampNote, notePlace } from './ChangeMarks';
import type { ChangeCue } from './steps';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bounds = { left: 0.25, top: 0.5, width: 0.125, height: 0.0625 };
const CUES: readonly ChangeCue[] = [
  { key: 'folio', kind: 'folio', mode: 'here', anchor: { page: 4, bounds } },
  { key: 'widow-4', kind: 'widow', mode: 'gone', anchor: { page: 4 } },
  { key: 'orphan-5', kind: 'orphan', mode: 'gone', anchor: { page: 5, bounds } },
  { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: 7, block: 2 } },
];

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

const marks = () => [...host.querySelectorAll<HTMLElement>('[data-change-cue]')];
const note = (key: string) => host.querySelector(`[data-change-cue="${key}"] [data-change-note]`)!;

function show(cues: readonly ChangeCue[], page: number, dismiss = vi.fn()) {
  const value: ChangeCuesValue = { cues, dismiss };
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <ChangeCuesContext.Provider value={value}><ChangeMarks page={page} /></ChangeCuesContext.Provider>
    </I18nProvider>,
  ));
  return dismiss;
}

it('renders nothing outside a running tutorial or with no cue shown', () => {
  act(() => root.render(<ChangeMarks page={4} />));
  expect(host.innerHTML).toBe('');
  act(() => root.render(<ChangeCuesContext.Provider value={NO_CHANGE_CUES}><ChangeMarks page={4} /></ChangeCuesContext.Provider>));
  expect(host.innerHTML).toBe('');
});

it('marks only the cues printed on its own page, where the core measured them', () => {
  show(CUES, 4);
  const [folio, widow] = marks();
  expect(marks().map((el) => el.dataset.changeCue)).toEqual(['folio', 'widow-4']);
  expect(folio.style).toMatchObject({
    left: 'calc(25% - 3px)', top: 'calc(50% - 3px)', width: 'calc(12.5% + 6px)', height: 'calc(6.25% + 6px)',
  });
  expect(folio.dataset).toMatchObject({ changeKind: 'folio', changeMode: 'here' });
  expect(folio.dataset.changePage).toBeUndefined();
  // No measured box: the mark stands for the whole page.
  expect(widow.style.inset).toBe('0');
  expect(widow.dataset.changePage).toBe('');
});

it('draws a change that is here now solid and one that was here dashed', () => {
  show(CUES, 4);
  const [folio, widow] = marks();
  expect(folio.dataset.changeMode).toBe('here');
  expect(widow.dataset.changeMode).toBe('gone');
});

it('says what changed for each kind, with real plural forms and the reason on its Info tip', () => {
  const at = (cue: Omit<ChangeCue, 'key' | 'anchor'>): ChangeCue => ({ key: cue.kind, anchor: { page: 9, bounds }, ...cue });
  const cases: [ChangeCue, string, string | null][] = [
    [at({ kind: 'folio', mode: 'here' }), 'Page number, now here.', 'Each page now shows its number. The title page and blank pages stay without one.'],
    [at({ kind: 'widow', mode: 'gone' }), 'This line was alone at the top of the page. Now it’s with its paragraph.',
      'A line left alone at the top of a page is called a widow. The guard keeps it with the rest of its paragraph.'],
    [at({ kind: 'orphan', mode: 'gone' }), 'This line was alone at the bottom. Now it’s with its paragraph.',
      'A paragraph’s first line left alone at the bottom of a page is called an orphan. The guard moves it to the next page with its paragraph.'],
    [at({ kind: 'short_page', mode: 'here', facts: { lines: 1 } }), 'Only 1 line on this page.',
      'A chapter that ends with a few lines on a page of their own wastes paper and looks unfinished.'],
    [at({ kind: 'short_page', mode: 'here', facts: { lines: 3 } }), 'Only 3 lines on this page.',
      'A chapter that ends with a few lines on a page of their own wastes paper and looks unfinished.'],
    [at({ kind: 'ending_moved', mode: 'gone', facts: { lines: 1, from: 9, to: 8 } }), 'This page had only 1 line. It now fits on page 8.',
      'The next chapter still starts on a right-hand page, so the page before it is left blank.'],
    [at({ kind: 'ending_moved', mode: 'gone', facts: { lines: 3, from: 9, to: 8 } }), 'This page had only 3 lines. They now fit on page 8.',
      'The next chapter still starts on a right-hand page, so the page before it is left blank.'],
    [at({ kind: 'ending_moved', mode: 'here', facts: { lines: 3, from: 10, to: 9 }, chapter: 'Chapter II' }),
      '“Chapter II” now ends on page 9.', null],
  ];
  for (const [cue, text, tip] of cases) {
    show([cue], 9);
    const shown = note(cue.key);
    expect(shown.firstElementChild!.textContent, text).toBe(text);
    const info = shown.querySelector('[data-q-tip]:not([aria-label="Hide this mark"])');
    expect(info?.getAttribute('data-q-tip') ?? null, text).toBe(tip);
  }
});

it('hides the mark it belongs to when the learner presses ×', () => {
  const dismiss = show(CUES, 5);
  const hide = note('orphan-5').querySelector<HTMLButtonElement>('button[aria-label="Hide this mark"]')!;
  act(() => hide.click());
  expect(dismiss).toHaveBeenCalledWith('orphan-5');
});

describe('moving focus on from a hidden note', () => {
  const hideOf = (key: string) => note(key).querySelector<HTMLButtonElement>('button[aria-label="Hide this mark"]')!;
  /** The guide's controls, by the attributes the guide renders. */
  function guide(...parts: ('next' | 'skip' | 'title')[]) {
    const els = parts.map((part) => {
      const el = document.createElement(part === 'title' ? 'h2' : 'button');
      if (part === 'title') {
        el.dataset.tutorialTitle = '';
        el.tabIndex = -1;
      } else el.dataset.tutorialTarget = part;
      document.body.append(el);
      return el;
    });
    return els;
  }
  /** The page slot the canvas mounts the marks in. */
  function onPage(page: number) {
    const slot = document.createElement('div');
    slot.dataset.canvasPage = String(page);
    slot.append(host);
    document.body.append(slot);
    return slot;
  }
  afterEach(() => {
    document.body.replaceChildren();
  });

  it('goes to the next note, else to the guide\'s Next', () => {
    const [next] = guide('next', 'title');
    onPage(4);
    show(CUES, 4);
    hideOf('folio').focus();
    act(() => hideOf('folio').click());
    expect(document.activeElement).toBe(hideOf('widow-4'));
    show(CUES.filter((cue) => cue.key === 'widow-4'), 4);
    hideOf('widow-4').focus();
    act(() => hideOf('widow-4').click());
    expect(document.activeElement).toBe(next);
  });

  it('goes to Skip, else the guide title, while the step has no Next', () => {
    const [skip, title] = guide('skip', 'title');
    onPage(4);
    show(CUES.filter((cue) => cue.key === 'folio'), 4);
    hideOf('folio').focus();
    act(() => hideOf('folio').click());
    expect(document.activeElement).toBe(skip);
    skip.remove();
    show(CUES.filter((cue) => cue.key === 'folio'), 4);
    hideOf('folio').focus();
    act(() => hideOf('folio').click());
    expect(document.activeElement).toBe(title);
  });

  it('passes over a Next that is turned off while the book changes', () => {
    for (const off of ['disabled', 'aria-disabled'] as const) {
      const [next, title] = guide('next', 'title');
      next.setAttribute(off, off === 'disabled' ? '' : 'true');
      onPage(4);
      show(CUES.filter((cue) => cue.key === 'folio'), 4);
      hideOf('folio').focus();
      act(() => hideOf('folio').click());
      expect(document.activeElement).toBe(title);
      document.body.replaceChildren();
    }
  });

  it('stays on the marked page when no guide control shows, never on the body', () => {
    const slot = onPage(4);
    show(CUES.filter((cue) => cue.key === 'folio'), 4);
    hideOf('folio').focus();
    act(() => hideOf('folio').click());
    expect(document.activeElement).toBe(slot);
  });
});

/** Holds animation frames until the test runs them. */
function holdFrames() {
  const queue = new Map<number, FrameRequestCallback>();
  let last = 0;
  vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
    queue.set(++last, callback);
    return last;
  });
  vi.spyOn(window, 'cancelAnimationFrame').mockImplementation((id) => {
    queue.delete(id);
  });
  return () => act(() => {
    const due = [...queue.values()];
    queue.clear();
    for (const callback of due) callback(0);
  });
}

describe('the live region for change notes', () => {
  afterEach(() => vi.restoreAllMocks());
  const say = (cues: readonly ChangeCue[], visit: string, withMarks = false) => act(() => root.render(
    <I18nProvider initialLocale="en">
      <ChangeCuesContext.Provider value={{ cues, dismiss: vi.fn() }}>
        {withMarks && <ChangeMarks page={4} />}
        <ChangeAnnouncer visit={visit} />
      </ChangeCuesContext.Provider>
    </I18nProvider>,
  ));
  const region = () => host.querySelector('[data-testid="tutorial-change-announcer"]')!;
  const folio = CUES.filter((cue) => cue.key === 'folio');

  it('says each note once per visit, not from the notes themselves', () => {
    const frame = holdFrames();
    const settle = () => { frame(); frame(); };
    say(folio, 'v1', true);
    settle();
    expect(region().getAttribute('aria-live')).toBe('polite');
    expect(region().textContent).toBe('Page number, now here.');
    expect(host.querySelectorAll('[aria-live], [role="status"]')).toHaveLength(1);
    // A recompile that hides and brings back the same cue says nothing new.
    say([], 'v1', true);
    say(folio, 'v1', true);
    settle();
    expect(region().textContent).toBe('Page number, now here.');
    say(CUES.slice(0, 2), 'v1', true);
    settle();
    expect(region().textContent).toBe('This line was alone at the top of the page. Now it’s with its paragraph.');
  });

  it('empties the region, then says the same note again two frames later on a new visit', () => {
    const frame = holdFrames();
    say(folio, 'v1');
    frame();
    frame();
    expect(region().textContent).toBe('Page number, now here.');
    // Screen readers merge an empty and a refill that land in one rendering frame, and an update
    // that starts from a click can share its first frame with the empty, so the refill waits for
    // the frame after it.
    say(folio, 'v2');
    expect(region().textContent).toBe('');
    frame();
    expect(region().textContent).toBe('');
    frame();
    expect(region().textContent).toBe('Page number, now here.');
  });

  it('keeps no words from the last visit while a new visit has no note yet', () => {
    const frame = holdFrames();
    say(folio, 'v1');
    frame();
    frame();
    say([], 'v2');
    frame();
    frame();
    expect(region().textContent).toBe('');
  });

  it('drops a pending note when the region unmounts, in either frame', () => {
    for (const ranBefore of [0, 1]) {
      const frame = holdFrames();
      say(folio, `v${ranBefore}`);
      const stale = region();
      for (let i = 0; i < ranBefore; i++) frame();
      act(() => root.unmount());
      frame();
      frame();
      expect(stale.textContent).toBe('');
      root = createRoot(host);
      vi.restoreAllMocks();
    }
  });
});

it('sets the note outside the page on its outer side when there is room, else under or over the mark', () => {
  const room = { outside: 200, below: 300, above: 300, noteHeight: 60 };
  expect(notePlace({ ...room, side: 'left' })).toBe('outside-left');
  expect(notePlace({ ...room, side: 'right' })).toBe('outside-right');
  // A phone page fills the stage: no room beside it.
  expect(notePlace({ ...room, side: 'right', outside: 12 })).toBe('below');
  // A folio at the foot of the page: no room above the canvas pill, so the note goes over it.
  expect(notePlace({ side: 'right', outside: 12, below: 20, above: 500, noteHeight: 60 })).toBe('above');
  expect(notePlace({ side: 'left', outside: 12, below: 80, above: 500, noteHeight: 60 })).toBe('below');
});

describe('keeping a note inside the stage', () => {
  // The visible stage: 390px wide, from y 60 to the canvas pill's band at 700.
  const port = { left: 0, top: 60, right: 390, bottom: 700 };
  const at = (box: { left: number; top: number; width: number; height: number }) => {
    const { dx, dy } = clampNote(box, port);
    return { left: box.left + dx, top: box.top + dy, right: box.left + dx + box.width, bottom: box.top + dy + box.height };
  };

  it('leaves a note that fits where its place put it', () => {
    expect(at({ left: 40, top: 200, width: 180, height: 60 })).toEqual({ left: 40, top: 200, right: 220, bottom: 260 });
  });

  it('pulls a note anchored to a mark near the inner edge back in from the left', () => {
    expect(at({ left: -120, top: 300, width: 180, height: 60 })).toMatchObject({ left: 4, right: 184 });
  });

  it('pulls a note over a whole-page mark down from above the stage', () => {
    expect(at({ left: 100, top: -40, width: 180, height: 60 })).toMatchObject({ top: 64, bottom: 124 });
  });

  it('pulls a tall note centred on a line near the foot up above the pill, and one at the head down', () => {
    expect(at({ left: 100, top: 660, width: 150, height: 120 })).toMatchObject({ top: 576, bottom: 696 });
    expect(at({ left: 100, top: 20, width: 150, height: 120 })).toMatchObject({ top: 64 });
  });

  it('keeps the start of a note wider or taller than the stage in view', () => {
    expect(at({ left: -50, top: -50, width: 500, height: 800 })).toMatchObject({ left: 4, top: 64 });
  });

  it('follows a scrolled stage without subscribing again on each frame', () => {
    const frame = holdFrames();
    let observed = 0;
    vi.stubGlobal('ResizeObserver', class {
      observe() { observed++; }
      disconnect() {}
    });
    const scrollSubscribed = vi.spyOn(document, 'addEventListener');
    // The stage is the 1024 x 768 window. Each scroll moves the note 10px further past the pill.
    let scrolled = 0;
    const rect = (left: number, top: number, width: number, height: number) =>
      ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON() {} }) as DOMRect;
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      if (this.hasAttribute('data-page-side')) return rect(0, 0, 1024, 768);
      if (this.hasAttribute('data-change-note')) {
        const [, dx = '0', dy = '0'] = /translate\((-?\d+)px, (-?\d+)px\)/.exec((this as HTMLElement).style.transform) ?? [];
        return rect(100 + Number(dx), 690 + scrolled * 10 + Number(dy), 180, 60);
      }
      return rect(100, 100, 50, 20);
    });
    const slot = document.createElement('div');
    slot.dataset.pageSide = 'right';
    slot.append(host);
    document.body.append(slot);
    try {
      show(CUES.filter((cue) => cue.key === 'folio'), 4);
      const shown = () => (note('folio') as HTMLElement).style.transform;
      // Above the pill's band: 768 - 52 - 4 = 712, so a note from 690 to 750 moves up 38px.
      expect(shown()).toBe('translate(0px, -38px)');
      const subscribed = { observed, scroll: scrollSubscribed.mock.calls.filter(([type]) => type === 'scroll').length };
      for (let i = 0; i < 3; i++) {
        scrolled++;
        act(() => document.dispatchEvent(new Event('scroll')));
        frame();
      }
      expect(shown()).toBe('translate(0px, -68px)');
      expect({ observed, scroll: scrollSubscribed.mock.calls.filter(([type]) => type === 'scroll').length }).toEqual(subscribed);
    } finally {
      document.body.replaceChildren();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });

  it('clamps strictly inside a scrollbar-narrowed stage and re-clamps when a scrollbar changes clientWidth', () => {
    const frame = holdFrames();
    const observedEls = new Set<Element>();
    let onResize: (() => void) | null = null;
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: () => void) {
        onResize = cb;
      }
      observe(el: Element) { observedEls.add(el); }
      disconnect() { observedEls.clear(); }
    });
    const rect = (left: number, top: number, width: number, height: number) =>
      ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON() {} }) as DOMRect;

    const stage = document.createElement('div');
    stage.style.overflowX = 'auto';
    stage.style.overflowY = 'auto';
    let clientWidth = 360;
    Object.defineProperties(stage, {
      clientLeft: { value: 0 },
      clientTop: { value: 0 },
      clientWidth: { get: () => clientWidth },
      clientHeight: { value: 498 },
      offsetWidth: { value: 360 },
      offsetHeight: { value: 498 },
    });
    const slot = document.createElement('div');
    slot.dataset.pageSide = 'left';
    slot.append(host);
    stage.append(slot);
    document.body.append(stage);

    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      if (this === stage) return rect(0, 80, 360, 498);
      if (this === slot) return rect(26.5, 92, 307, 434);
      if (this.hasAttribute('data-change-note')) {
        const [, dx = '0', dy = '0'] = /translate\((-?\d+)px, (-?\d+)px\)/.exec((this as HTMLElement).style.transform) ?? [];
        // Fractional unshifted right edge (54.4 + 336 = 390.4) tests outward rounding.
        return rect(54.4 + Number(dx), 140 + Number(dy), 336, 48);
      }
      return rect(54.4, 120, 220, 14);
    });

    try {
      show(CUES.filter((cue) => cue.key === 'folio'), 4);
      const noteEl = note('folio') as HTMLElement;
      // 390.4 -> clamped inside 360 - 4 = 356 => shift = -34.4 => rounded outward to -35 (right = 355.4 <= 356).
      expect(noteEl.style.transform).toBe('translate(-35px, 0px)');
      expect(noteEl.getBoundingClientRect().right).toBeLessThanOrEqual(360 - 4);
      expect(observedEls.has(stage)).toBe(true);

      // A 7px vertical scrollbar narrows clientWidth to 353: stage resize re-clamps inside 353 - 4 = 349.
      clientWidth = 353;
      act(() => {
        onResize?.();
        frame();
      });
      expect(noteEl.style.transform).toBe('translate(-42px, 0px)');
      expect(noteEl.getBoundingClientRect().right).toBeLessThanOrEqual(353 - 4);
    } finally {
      document.body.replaceChildren();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    }
  });
});

it('marks a page only once the page itself is painted', async () => {
  const context = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    setTransform: vi.fn(),
  } as unknown as CanvasRenderingContext2D);
  let paint!: () => void;
  const held = new Promise<void>((resolve) => { paint = resolve; });
  const doc = {
    loadingTask: { docId: 'book' },
    getPage: async () => ({
      getViewport: () => ({ width: 100, height: 200 }),
      render: () => ({ cancel: vi.fn(), promise: held }),
      cleanup: vi.fn(),
    }),
  } as unknown as PDFDocumentProxy;
  const handle = createStudioStore({ createClient: async () => createMockClient() });
  try {
    await act(async () => root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={handle.store}>
          <ChangeCuesContext.Provider value={{ cues: CUES, dismiss: vi.fn() }}>
            <PdfPageCanvas doc={doc} pageNumber={5} scale={1} reload={vi.fn()} overlay={ChangeMarks} />
          </ChangeCuesContext.Provider>
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ));
    expect(marks()).toEqual([]);
    await act(async () => paint());
    expect(marks().map((el) => el.dataset.changeCue)).toEqual(['orphan-5']);
  } finally {
    act(() => root.unmount());
    handle.dispose();
    context.mockRestore();
  }
});
