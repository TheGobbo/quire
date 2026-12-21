// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { HoverTipLayer } from './HoverTipLayer';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('keeps a long-press tip up in proportion to its length', () => {
  vi.useFakeTimers();
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  const target = document.body.appendChild(document.createElement('button'));
  target.getBoundingClientRect = () => new DOMRect(100, 100, 80, 24);
  const tip = () => document.querySelector('[data-testid="hover-tooltip"]');
  /** Milliseconds the tip stays after the press opens it. */
  const shownFor = (text: string) => {
    target.setAttribute('data-q-tip', text);
    act(() => {
      target.dispatchEvent(new PointerEvent('pointerdown', {
        bubbles: true, pointerType: 'touch', pointerId: 1, isPrimary: true,
      }));
    });
    act(() => { vi.advanceTimersByTime(450); });
    expect(tip()?.textContent).toBe(text);
    let ms = 0;
    while (tip() && ms < 60_000) {
      act(() => { vi.advanceTimersByTime(100); });
      ms += 100;
    }
    act(() => {
      target.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerType: 'touch', pointerId: 1 }));
    });
    return ms;
  };
  try {
    act(() => root.render(<HoverTipLayer />));
    const short = shownFor('Zoom in');
    const long = shownFor('m'.repeat(160));
    expect(short).toBeGreaterThanOrEqual(2000);
    expect(short).toBeLessThan(3000);
    // Comfortable reading speed for help text is at most about 20 letters a second.
    expect(long).toBeGreaterThanOrEqual(160 * 50);
    expect(long).toBeLessThan(15_000);
  } finally {
    act(() => root.unmount());
    host.remove();
    target.remove();
    vi.useRealTimers();
  }
});

it.each(['menu', 'listbox', 'popover'])('only a menu item can show a tip over an open %s', async (kind) => {
  vi.useFakeTimers();
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  try {
    act(() => root.render(
      <>
        <HoverTipLayer />
        <button data-q-tip="Background" />
        <div data-open="" role={kind} data-q-slot={kind}>
          <div role="menuitem" aria-disabled="true" data-q-tip="Apply open edits"><span>Split</span></div>
        </div>
      </>,
    ));
    const hover = (selector: string) => {
      const el = host.querySelector<HTMLElement>(selector)!;
      el.closest('[data-q-tip]')!.getBoundingClientRect = () => new DOMRect(100, 100, 80, 24);
      act(() => {
        el.dispatchEvent(new PointerEvent('pointerover', { bubbles: true, pointerType: 'mouse' }));
        el.closest('[role="menuitem"]')?.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
        vi.advanceTimersByTime(400);
      });
      return host.querySelector('[role="tooltip"]')?.textContent;
    };
    expect(hover('button')).toBeUndefined();
    expect(hover('span')).toBe(kind === 'menu' ? 'Apply open edits' : undefined);
    await act(async () => { root.render(<><HoverTipLayer /></>); });
    expect(host.querySelector('[role="tooltip"]')).toBeNull();
  } finally {
    act(() => root.unmount());
    host.remove();
    vi.useRealTimers();
  }
});
