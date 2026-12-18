// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { ChangeCuesContext } from './ChangeMarks';
import type { ChangeCue } from './steps';
import { TextChangeMarks } from './TextChangeMarks';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const BEFORE = '"We have not cared," said Lord Canterville, "since my grandaunt\'s fit."';
const AFTER = '“We have not cared,” said Lord Canterville, “since my grandaunt’s fit.”';
const CUE: ChangeCue = { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: 7, block: 2 }, before: BEFORE };

/** The browser's Custom Highlight API, which happy-dom lacks. */
class FakeHighlight {
  ranges: Range[];
  constructor(...ranges: Range[]) {
    this.ranges = ranges;
  }
}

let host: HTMLDivElement;
let root: Root;
let highlights: Map<string, FakeHighlight>;
beforeEach(() => {
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
  highlights = new Map();
  vi.stubGlobal('CSS', { highlights });
  vi.stubGlobal('Highlight', FakeHighlight);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

/**
 * A Text view column: the live paragraph, or its editor while it is open, then the layer the
 * view mounts after its blocks.
 */
function show(nodeId: number, dismiss = vi.fn(), { editing = false, text = AFTER } = {}) {
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <ChangeCuesContext.Provider value={{ cues: [CUE], dismiss }}>
        <div>
          <div data-block-index="2">
            {editing ? <textarea defaultValue={text} /> : <div data-block-prose="">{text}</div>}
          </div>
          <TextChangeMarks nodeId={nodeId} />
        </div>
      </ChangeCuesContext.Provider>
    </I18nProvider>,
  ));
  return dismiss;
}

const glyphs = () => highlights.get('quire-change-glyph')?.ranges.map((range) => range.toString()) ?? [];
const radio = (name: string) =>
  [...host.querySelectorAll<HTMLElement>('[role="radio"]')].find((el) => el.textContent === name)!;

it('marks only a paragraph of the chapter the Text view shows', () => {
  show(8);
  expect(host.querySelector('[data-change-cue]')).toBeNull();
  expect(glyphs()).toEqual([]);
});

it('After colours the curled quotes of the live paragraph and leaves it editable', () => {
  show(7);
  expect(host.querySelector('[data-change-cue="quotes"]')?.hasAttribute('data-compare')).toBe(true);
  expect(glyphs()).toEqual(['“', '”', '“', '’', '”']);
  expect(host.querySelector('[data-change-before]')).toBeNull();
  // The live paragraph keeps its own text: the layer never writes into the editor.
  expect(host.querySelector('[data-block-prose]')?.textContent).toBe(AFTER);
});

it('Before lays the paragraph as it read over the live one, with its straight quotes marked', () => {
  show(7);
  act(() => radio('Before').click());
  const before = host.querySelector('[data-change-before]')!;
  expect(before.textContent).toBe(BEFORE);
  expect([...before.querySelectorAll('mark')].map((m) => m.textContent)).toEqual(['"', '"', '"', "'", '"']);
  expect(glyphs()).toEqual([]);
  act(() => radio('After').click());
  expect(host.querySelector('[data-change-before]')).toBeNull();
  expect(glyphs()).toHaveLength(5);
});

it('hides the mark when the learner presses ×', () => {
  const dismiss = show(7);
  act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Hide this mark"]')!.click());
  expect(dismiss).toHaveBeenCalledWith('quotes');
});

it('offers no Before and After while the paragraph\'s editor is open, and drops a Before text shown', async () => {
  show(7);
  act(() => radio('Before').click());
  expect(host.querySelector('[data-change-before]')).not.toBeNull();
  show(7, vi.fn(), { editing: true });
  // The layer follows the column on the next frame after it changes.
  await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  expect(host.querySelector('[data-change-cue="quotes"]')).not.toBeNull();
  expect(host.querySelector('[data-change-before]')).toBeNull();
  expect(host.querySelectorAll('[role="radio"]')).toHaveLength(0);
});

it('shows After again once the learner closes an editor opened while Before showed', async () => {
  const frame = () => act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  show(7);
  act(() => radio('Before').click());
  show(7, vi.fn(), { editing: true });
  await frame();
  show(7);
  await frame();
  expect(host.querySelector('[data-change-before]')).toBeNull();
  expect(radio('After').getAttribute('aria-checked')).toBe('true');
  expect(glyphs()).toHaveLength(5);
});

it('colours the quotation marks the book\'s language uses, not only English ones', () => {
  show(7, vi.fn(), { text: '„Wir haben nicht“, sagte er, «oui», ‚so‘ und ‹non›.' });
  expect(glyphs()).toEqual(['„', '“', '«', '»', '‚', '‘', '‹', '›']);
});

describe('where the note sits in the Text view', () => {
  /** Lays the live paragraph out this tall in a 768px window. */
  function tall(height: number) {
    const real = HTMLElement.prototype.getBoundingClientRect;
    return vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      return this.hasAttribute('data-block-prose')
        ? { top: 100, left: 40, right: 640, bottom: 100 + height, width: 600, height, x: 40, y: 100, toJSON: () => ({}) }
        : real.call(this);
    });
  }

  it('sits over a paragraph taller than half the visible Text view, where it is seen first', () => {
    const spy = tall(600);
    try {
      show(7);
      expect(host.querySelector('[data-change-note]')?.getAttribute('data-place')).toBe('above');
    } finally {
      spy.mockRestore();
    }
  });

  it('sits under a short paragraph', () => {
    const spy = tall(120);
    try {
      show(7);
      expect(host.querySelector('[data-change-note]')?.getAttribute('data-place')).toBe('below');
    } finally {
      spy.mockRestore();
    }
  });
});
