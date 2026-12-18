// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { type TrackedBox, type TrackedMeasurement, useTrackedRect, useTrackedRects } from './useTrackedRect';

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
  return (node: ReturnType<typeof createElement>) => act(() => root.render(node));
}

describe('useTrackedRect', () => {
  it('resets its tracked element state across a null key and key changes', () => {
    vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame'] });
    onTestFinished(() => { vi.useRealTimers(); });

    const el = document.createElement('button');
    el.getBoundingClientRect = () => new DOMRect(40, 50, 100, 30);
    document.body.append(el);
    onTestFinished(() => el.remove());

    const results: (TrackedBox | null)[] = [];
    function Host({ trackKey }: { trackKey: string | null }) {
      const box = useTrackedRect(trackKey, () => el);
      results.push(box);
      return null;
    }

    const render = mount();
    render(createElement(Host, { trackKey: 'k' }));
    act(() => vi.advanceTimersByTime(20));
    const first = results.at(-1);
    expect(first).not.toBeNull();

    // Turning tracking off must release the previously observed element reference.
    render(createElement(Host, { trackKey: null }));
    expect(results.at(-1)).toBeNull();

    // Re-enabling the same key observes the element fresh, producing a new TrackedBox instance.
    render(createElement(Host, { trackKey: 'k' }));
    act(() => vi.advanceTimersByTime(20));
    const second = results.at(-1);
    expect(second).toEqual(first);
    expect(second).not.toBe(first);

    // Changing directly to a new key clears the previous measurement until the new key measures.
    render(createElement(Host, { trackKey: 'other' }));
    expect(results.at(-1)).toBeNull();
    act(() => vi.advanceTimersByTime(20));
    const third = results.at(-1);
    expect(third).toEqual(first);
    expect(third).not.toBe(second);
  });
});

describe('useTrackedRects', () => {
  it('passes aligned (element, box | null) pairs to onMeasure and returns the same pairs', () => {
    vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame'] });
    onTestFinished(() => { vi.useRealTimers(); });

    const first = document.createElement('div');
    first.getBoundingClientRect = () => new DOMRect(10, 20, 100, 40);
    const hidden = document.createElement('div');
    hidden.getBoundingClientRect = () => new DOMRect(0, 0, 0, 0);
    const last = document.createElement('div');
    last.getBoundingClientRect = () => new DOMRect(200, 60, 80, 30);
    document.body.append(first, hidden, last);
    onTestFinished(() => {
      first.remove();
      hidden.remove();
      last.remove();
    });

    const measured: (readonly TrackedMeasurement[])[] = [];
    const returned: (readonly TrackedMeasurement[])[] = [];
    function Host({ trackKey }: { trackKey: string | null }) {
      const entries = useTrackedRects(trackKey, () => [first, hidden, last], {
        onMeasure: (next) => measured.push(next),
      });
      returned.push(entries);
      return null;
    }

    const render = mount();
    render(createElement(Host, { trackKey: 'multi' }));
    act(() => vi.advanceTimersByTime(20));

    const onMeasureEntries = measured.at(-1);
    const stateEntries = returned.at(-1);
    expect(onMeasureEntries).toHaveLength(3);
    expect(onMeasureEntries!.map((e) => e.element)).toEqual([first, hidden, last]);
    expect(onMeasureEntries![0].box).not.toBeNull();
    expect(onMeasureEntries![1].box).toBeNull();
    expect(onMeasureEntries![2].box).not.toBeNull();
    expect(stateEntries).toEqual(onMeasureEntries);

    // Turning tracking off clears the stored measurements so no element references linger.
    render(createElement(Host, { trackKey: null }));
    expect(returned.at(-1)).toEqual([]);
  });
});
