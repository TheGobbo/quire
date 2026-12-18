// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { ChangeCuesContext } from './ChangeMarks';
import type { ChangeCue } from './steps';
import { TextChangeMarks, textNotePlace } from './TextChangeMarks';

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

/** A Text view column: the live paragraph, then the layer the view mounts after its blocks. */
function show(nodeId: number, dismiss = vi.fn()) {
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <ChangeCuesContext.Provider value={{ cues: [CUE], dismiss }}>
        <div>
          <div data-block-index="2"><div data-block-prose="">{AFTER}</div></div>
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

it('puts the note over a paragraph taller than half the visible Text view, else under it', () => {
  expect(textNotePlace(400, 600)).toBe('above');
  expect(textNotePlace(300, 600)).toBe('below');
  expect(textNotePlace(120, 600)).toBe('below');
});
