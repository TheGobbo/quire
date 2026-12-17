// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { ToolIntro, toolIntroKey } from './ToolIntro';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
});

/** Opens the panel: a header with a close button, the intro, and a body control. */
function openPanel() {
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(
        'div',
        null,
        createElement('div', { 'data-q-slot': 'pane-header' }, createElement('button', { id: 'close' }, 'Close')),
        createElement(ToolIntro, { tool: 'smart', children: 'Lists quotes.' }),
        createElement('button', { id: 'rule' }, 'Rule'),
      ),
    ),
  );
  const close = () => {
    act(() => root.unmount());
    host.remove();
  };
  onTestFinished(() => {
    if (host.isConnected) close();
  });
  const intro = () => host.querySelector('[data-testid="tool-intro-smart"]');
  const press = (id: string) => act(() => host.querySelector<HTMLElement>(`#${id}`)!.click());
  return { intro, press, close };
}

describe('ToolIntro', () => {
  it('shows its line as real text until the tool is used', () => {
    const panel = openPanel();
    expect(panel.intro()?.textContent).toBe('Lists quotes.');
    panel.press('close');
    expect(window.localStorage.getItem(toolIntroKey('smart'))).toBeNull();
  });

  it('remembers the first press on a control and keeps the line for the rest of the visit', () => {
    const panel = openPanel();
    panel.press('rule');
    expect(window.localStorage.getItem(toolIntroKey('smart'))).toBe('1');
    expect(panel.intro()).not.toBeNull();
  });

  it('is gone from the next opening once used', () => {
    const first = openPanel();
    first.press('rule');
    first.close();
    expect(openPanel().intro()).toBeNull();
    expect(window.localStorage.getItem(toolIntroKey('inspector'))).toBeNull();
  });

  it('shows every time when storage is unavailable', () => {
    // A browser that blocks site data throws on the first touch of `localStorage`.
    const storage = window.localStorage;
    const blocked = vi.spyOn(window, 'localStorage', 'get').mockImplementation(() => {
      throw new DOMException('denied', 'SecurityError');
    });
    const first = openPanel();
    expect(first.intro()).not.toBeNull();
    first.press('rule');
    first.close();
    expect(openPanel().intro()).not.toBeNull();
    blocked.mockRestore();
    expect(storage.getItem(toolIntroKey('smart'))).toBeNull();
  });
});
