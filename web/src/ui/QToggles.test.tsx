// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { QCheckbox } from './QToggles';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('reserves only plain Shift+Space for a range and toggles a mixed checkbox once', () => {
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  const change = vi.fn();
  act(() => root.render(<QCheckbox checked={false} indeterminate label="Chapters" onChange={change} />));
  const checkbox = host.querySelector<HTMLElement>('[role="checkbox"]')!;
  const press = (options: KeyboardEventInit) => {
    const init = { key: ' ', shiftKey: true, bubbles: true, cancelable: true, ...options };
    const down = new KeyboardEvent('keydown', init);
    act(() => {
      checkbox.dispatchEvent(down);
      checkbox.dispatchEvent(new KeyboardEvent('keyup', init));
    });
    return down.defaultPrevented;
  };
  for (const modifier of ['altKey', 'ctrlKey', 'metaKey', 'isComposing']) {
    expect(press({ [modifier]: true }), modifier).toBe(false);
  }
  expect(change).not.toHaveBeenCalled();
  expect(press({})).toBe(true);
  expect(press({ repeat: true })).toBe(true);
  expect(change).toHaveBeenCalledExactlyOnceWith(true, { shiftKey: true });
});
