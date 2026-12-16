// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { QToastStack, type ToastNotice } from './QPrimitives';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function domRect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    x: left,
    y: top,
    left,
    top,
    width,
    height,
    right: left + width,
    bottom: top + height,
    toJSON: () => ({}),
  } as DOMRect;
}

function setBox(el: HTMLElement, left: number, top: number, width: number, height: number) {
  el.getBoundingClientRect = () => domRect(left, top, width, height);
  Object.defineProperty(el, 'offsetHeight', { configurable: true, value: height });
  Object.defineProperty(el, 'offsetWidth', { configurable: true, value: width });
}

describe('QToastStack DOM placement', () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;

  beforeEach(() => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 1280 });
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 800 });
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);
  });

  afterEach(() => {
    act(() => root.unmount());
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  const notice = (id: number, message: string): ToastNotice => ({
    id,
    tone: 'ok',
    message,
  });

  it.each([1, 2, 3])('fits all %i notices in free footer space before reducing a tall stack', (count) => {
    const dialog = document.createElement('div');
    dialog.setAttribute('data-q-slot', 'dialog');
    setBox(dialog, 240, 80, 800, 680);

    const body = document.createElement('div');
    body.setAttribute('data-q-dialog-body', '');
    setBox(body, 240, 140, 800, 560);
    dialog.appendChild(body);

    const footer = document.createElement('div');
    footer.setAttribute('data-q-dialog-footer', '');
    setBox(footer, 240, 700, 800, 56);

    const startBtn = document.createElement('button');
    setBox(startBtn, 256, 712, 90, 32);
    const endBtn = document.createElement('button');
    setBox(endBtn, 940, 712, 84, 32);
    footer.append(startBtn, endBtn);
    dialog.appendChild(footer);
    document.body.appendChild(dialog);

    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.getAttribute('data-testid') === 'toast-stack') {
        const height = this.hasAttribute('data-q-toast-lane') ? 36 : 200 * count;
        return domRect(480, 756 - height, 320, height);
      }
      return domRect(0, 0, 0, 0);
    });

    act(() => {
      const notices = Array.from({ length: count }, (_, id) => notice(id, 'Saved ' + id));
      root.render(<QToastStack toasts={notices} onDismiss={() => {}} />);
    });

    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]');
    expect(stack).not.toBeNull();
    expect(stack!.hasAttribute('data-q-dialog-open')).toBe(true);
    expect(stack!.hasAttribute('data-q-toast-docked')).toBe(true);
    expect(stack!.hasAttribute('data-q-toast-lane')).toBe(true);
    expect(stack!.hasAttribute('data-q-toast-dock-one')).toBe(false);
    expect(stack!.childElementCount).toBe(count);
    expect(stack!.style.getPropertyValue('--q-toast-left')).toBeTruthy();
    expect(stack!.style.getPropertyValue('--q-toast-right')).toBeTruthy();
    expect(stack!.style.getPropertyValue('--q-toast-lift')).toBeTruthy();
  });

  it.each(['ok', 'warn', 'danger'] as const)('keeps an actionable %s with its dialog as a sheet becomes active and inert', async (tone) => {
    const dialog = document.createElement('div');
    dialog.setAttribute('data-q-slot', 'dialog');
    setBox(dialog, 240, 80, 800, 680);

    const body = document.createElement('div');
    body.setAttribute('data-q-dialog-body', '');
    setBox(body, 240, 140, 800, 560);
    dialog.appendChild(body);

    const footer = document.createElement('div');
    footer.setAttribute('data-q-dialog-footer', '');
    setBox(footer, 240, 700, 800, 56);
    const fullRowBtn = document.createElement('button');
    setBox(fullRowBtn, 250, 712, 780, 32);
    footer.append(fullRowBtn);
    dialog.appendChild(footer);
    document.body.appendChild(dialog);

    const workspace = document.createElement('div');
    workspace.setAttribute('inert', '');
    const sheet = document.createElement('div');
    sheet.setAttribute('data-q-slot', 'dialog');
    setBox(sheet, 0, 0, 1280, 800);
    const sheetBody = document.createElement('div');
    sheetBody.setAttribute('data-q-dialog-body', '');
    setBox(sheetBody, 0, 60, 1280, 740);
    sheet.append(sheetBody);
    workspace.append(sheet);
    document.body.append(workspace);

    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.getAttribute('data-testid') === 'toast-stack') {
        return domRect(480, 690, 320, 84);
      }
      return domRect(0, 0, 0, 0);
    });

    const onDismiss = vi.fn();
    const parent = { ...notice(1, 'First'), tone, action: { label: 'Details', onClick: vi.fn() } };
    const sibling = notice(2, 'Second');
    const render = (...extra: ToastNotice[]) => {
      act(() => root.render(<QToastStack toasts={[parent, sibling, ...extra]} onDismiss={onDismiss} />));
    };
    render();
    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]');
    expect(stack).not.toBeNull();
    expect(stack!.hasAttribute('data-q-toast-docked')).toBe(true);
    expect(stack!.hasAttribute('data-q-toast-lane')).toBe(false);
    const lift = () => Number.parseFloat(stack!.style.getPropertyValue('--q-toast-lift'));
    // The footer starts at 700 in an 800px viewport.
    expect(lift()).toBeGreaterThanOrEqual(100);
    workspace.removeAttribute('inert');
    const deferred = () => stack!.hasAttribute('data-q-toast-deferred');
    await vi.waitFor(() => expect(deferred()).toBe(true));
    expect(stack!.style.getPropertyValue('--q-toast-lift')).toBe('');
    // A new notice can have the same wording. Its dismissal restores the earlier deferral.
    render({ ...parent, id: 3 });
    expect(deferred()).toBe(false);
    expect(lift()).toBeLessThan(100);
    render();
    expect(deferred()).toBe(true);
    workspace.setAttribute('inert', '');
    await vi.waitFor(() => expect(lift()).toBeGreaterThanOrEqual(100));
    expect(deferred()).toBe(false);
    expect(onDismiss).not.toHaveBeenCalled();
  });

  it.each([128, 740])('clears only carried, non-actionable successes when a new dialog has no spare footer room (%ipx body)', (height) => {
    const onDismiss = vi.fn();
    const imported = notice(1, 'Imported');
    const actionable = { ...notice(2, 'Saved'), action: { label: 'Details', onClick: vi.fn() } };
    const warning = { ...notice(3, 'Low resolution'), tone: 'warn' as const };
    const render = (toasts: ToastNotice[]) => {
      act(() => root.render(<QToastStack toasts={toasts} onDismiss={onDismiss} />));
    };
    render([imported, actionable, warning]);
    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]')!;
    setBox(stack, 500, 720, 280, 64);

    const dialog = document.createElement('div');
    dialog.setAttribute('data-q-slot', 'dialog');
    setBox(dialog, 0, 0, 1280, 800);
    const body = document.createElement('div');
    body.setAttribute('data-q-dialog-body', '');
    setBox(body, 0, 800 - height, 1280, height);
    dialog.append(body);
    document.body.append(dialog);
    const pending = document.createElement('div');
    pending.setAttribute('aria-busy', 'true');
    body.append(pending);
    render([imported, actionable, warning]);
    expect(onDismiss).not.toHaveBeenCalled();
    pending.remove();
    render([imported, actionable, warning]);
    expect(stack.hasAttribute('data-q-toast-deferred')).toBe(true);
    render([actionable, warning, notice(4, 'Copied')]);
    expect(stack.hasAttribute('data-q-toast-deferred')).toBe(false);
    render([actionable, warning]);
    expect(stack.hasAttribute('data-q-toast-deferred')).toBe(true);
    dialog.remove();
    render([actionable, warning]);
    expect(stack.hasAttribute('data-q-toast-deferred')).toBe(false);
    expect(onDismiss.mock.calls).toEqual([[imported.id]]);
  });

  // A 390x844 phone whose full-screen dialog ends above a bottom bar, as the tutorial strip does.
  describe.each([0, 32, 48, 56, 66, 106])('above a %ipx bar under a full-screen dialog', (barHeight) => {
    const overlaps = (a: DOMRect, b: DOMRect) =>
      a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;

    function openDialog(actions: readonly (readonly [number, number])[]) {
      const bottom = 844 - barHeight;
      const dialog = document.createElement('div');
      dialog.setAttribute('data-q-slot', 'dialog');
      setBox(dialog, 0, 0, 390, bottom);
      const body = document.createElement('div');
      body.setAttribute('data-q-dialog-body', '');
      setBox(body, 0, 48, 390, bottom - 48 - 56);
      const footer = document.createElement('div');
      footer.setAttribute('data-q-dialog-footer', '');
      setBox(footer, 0, bottom - 56, 390, 56);
      const buttons = actions.map(([left, width]) => {
        const button = document.createElement('button');
        setBox(button, left, bottom - 46, width, 36);
        return button;
      });
      footer.append(...buttons);
      dialog.append(body, footer);
      document.body.append(dialog);
      return buttons;
    }

    /** Lays the stack out from the styles the placement writes, resting 8px above the screen edge. */
    function layOutStack(stack: HTMLElement) {
      const px = (name: string, fallback: number) => {
        const value = Number.parseFloat(stack.style.getPropertyValue(name));
        return Number.isFinite(value) ? value : fallback;
      };
      stack.getBoundingClientRect = () => {
        const height = stack.hasAttribute('data-q-toast-lane') ? 34 : 42;
        const width = Math.min(300, px('--q-toast-max-w', 300));
        const left = px('--q-toast-left', 0);
        const right = 390 - px('--q-toast-right', 0);
        return domRect((left + right - width) / 2, 844 - Math.max(8, px('--q-toast-lift', 0)) - height, width, height);
      };
    }

    it.each([
      ['room between the footer actions', [[12, 32], [310, 68]]],
      ['a footer full of actions', [[12, 180], [200, 178]]],
    ] as const)('keeps every notice clear of the dialog actions with %s', (_, actions) => {
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: 390 });
      Object.defineProperty(window, 'innerHeight', { configurable: true, value: 844 });
      const bar = document.createElement('div');
      bar.setAttribute('data-q-toast-clear', '');
      setBox(bar, 0, 844 - barHeight, 390, barHeight);

      for (const origin of ['workspace', 'closed dialog', 'same dialog'] as const) {
        const dismiss = vi.fn();
        const saved = notice(1, 'Section updated');
        const render = (toasts: ToastNotice[]) =>
          act(() => root.render(<QToastStack toasts={toasts} onDismiss={dismiss} />));
        render([]);
        const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]')!;
        layOutStack(stack);

        const earlier = document.createElement('div');
        earlier.setAttribute('data-q-slot', 'dialog');
        setBox(earlier, 20, 300, 350, 200);
        if (origin === 'closed dialog') document.body.append(earlier);
        if (origin !== 'same dialog') render([saved]);
        // A closing dialog hands the notices back to the page before it leaves.
        earlier.setAttribute('inert', '');
        render(origin === 'same dialog' ? [] : [saved]);
        earlier.remove();

        document.body.append(bar);
        const buttons = openDialog(actions);
        render([saved]);

        const hidden = stack.hasAttribute('data-q-toast-deferred');
        const box = stack.getBoundingClientRect();
        const label = `${origin}, ${hidden ? 'hidden' : 'shown'} at ${box.top}`;
        // The reader is owed the result of an action in this dialog; earlier news may wait.
        if (origin === 'same dialog') expect(hidden, label).toBe(false);
        if (!hidden) {
          for (const button of buttons) expect(overlaps(box, button.getBoundingClientRect()), label).toBe(false);
          expect(overlaps(box, bar.getBoundingClientRect()), label).toBe(false);
        }
        // The bar moves the notice. It never changes whether the notice may stay.
        const roomInFooter = actions[0][1] === 32;
        expect(hidden, label).toBe(origin !== 'same dialog' && !roomInFooter);
        expect(dismiss.mock.calls, label).toEqual(origin === 'workspace' && !roomInFooter ? [[saved.id]] : []);

        render([]);
        document.querySelectorAll('[data-q-slot="dialog"]').forEach((el) => el.remove());
        bar.remove();
      }
    });
  });

  it.each([true, false])('wraps focus inside a modal with or without a leading link (%s)', (withLink) => {
    const dialog = document.createElement('div');
    dialog.setAttribute('data-q-slot', 'dialog');
    dialog.tabIndex = -1;
    setBox(dialog, 200, 40, 880, 720);
    const link = document.createElement('a');
    link.href = '#help';
    const disabled = document.createElement('button');
    disabled.disabled = true;
    dialog.append(disabled);
    if (withLink) dialog.append(link);
    document.body.append(dialog);

    act(() => {
      root.render(<QToastStack toasts={[notice(1, 'Saved')]} onDismiss={() => {}} />);
    });
    const card = dialog.querySelector<HTMLElement>('[role="status"]')!;
    const dismiss = card.querySelector('button')!;
    setBox(dismiss, 620, 700, 26, 26);
    act(() => {
      dismiss.focus();
      dismiss.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true }));
    });
    expect(document.activeElement).toBe(withLink ? link : card);
    if (!withLink) {
      act(() => {
        card.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true }));
      });
      expect(document.activeElement).toBe(dismiss);
    }
  });

  it('returns focus when a focused notice is retired without interrupting a newer interaction', () => {
    const opener = document.createElement('button');
    const other = document.createElement('input');
    document.body.append(opener, other);
    const render = (toasts: ToastNotice[]) => {
      act(() => root.render(<QToastStack toasts={toasts} onDismiss={() => {}} />));
    };
    for (const moved of [false, true]) {
      opener.focus();
      render([notice(1, 'Saved')]);
      act(() => document.querySelector<HTMLElement>('[data-testid="toast-ok"]')!.focus());
      if (moved) other.focus();
      render([]);
      expect(document.activeElement).toBe(moved ? other : opener);
    }
  });

  it('uses the bottom edge only while the workspace has no canvas or sheet', () => {
    const render = () => {
      act(() => root.render(<QToastStack toasts={[notice(1, 'Saved')]} onDismiss={() => {}} />));
    };
    render();
    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]')!;
    expect(stack.hasAttribute('data-q-toast-edge')).toBe(true);
    for (const attr of ['data-q-toast-area', 'data-q-toast-clear']) {
      const surface = document.createElement('div');
      surface.setAttribute(attr, '');
      setBox(surface, 0, 680, 1280, 120);
      document.body.append(surface);
      render();
      expect(stack.hasAttribute('data-q-toast-edge')).toBe(false);
      surface.remove();
      render();
      expect(stack.hasAttribute('data-q-toast-edge')).toBe(true);
    }
  });

  it('retires only idle workspace successes when clearing a control lifts the stack outside the canvas', () => {
    const dismiss = vi.fn();
    const imported = notice(1, 'Imported');
    const notices: ToastNotice[] = [
      imported,
      { ...notice(2, 'Saved'), action: { label: 'Show', onClick: vi.fn() } },
      { ...notice(3, 'Warning'), tone: 'warn' },
      { ...notice(4, 'Error'), tone: 'danger' },
      { ...notice(5, 'Progress'), tone: 'neutral' },
    ];
    const render = () => act(() => root.render(<QToastStack toasts={[...notices]} onDismiss={dismiss} />));
    render();
    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]')!;
    const area = document.createElement('div');
    area.setAttribute('data-q-toast-area', '');
    const control = document.createElement('button');
    control.setAttribute('data-q-toast-float', '');
    document.body.append(control);
    stack.getBoundingClientRect = () => {
      const inset = Number.parseFloat(stack.style.getPropertyValue('--q-toast-lift')) || 40;
      return domRect(480, window.innerHeight - inset - 100, 320, 100);
    };
    setBox(control, 500, 650, 280, 40);
    render();
    const top = stack.getBoundingClientRect().top;
    document.body.append(area);
    for (const y of [top - 100, top]) {
      setBox(area, 0, y, 1280, window.innerHeight - y);
      render();
    }
    setBox(area, 0, top + 1, 1280, window.innerHeight - top - 1);
    setBox(control, 50, 650, 280, 40);
    render();
    setBox(control, 500, 650, 280, 40);
    expect(dismiss).not.toHaveBeenCalled();
    const button = stack.querySelector('button')!;
    act(() => button.focus());
    expect(document.activeElement).toBe(button);
    render();
    expect(dismiss).not.toHaveBeenCalled();
    act(() => button.blur());
    render();
    expect(dismiss.mock.calls).toEqual([[imported.id]]);
  });

  it('lifts the toast stack above a floating canvas bar sharing horizontal columns', () => {
    const pill = document.createElement('div');
    pill.setAttribute('data-q-toast-float', '');
    setBox(pill, 500, 748, 280, 36);
    document.body.appendChild(pill);

    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.getAttribute('data-testid') === 'toast-stack') {
        return domRect(480, 740, 320, 44);
      }
      return domRect(0, 0, 0, 0);
    });

    act(() => {
      root.render(<QToastStack toasts={[notice(1, 'Compiled')]} onDismiss={() => {}} />);
    });

    const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]');
    expect(stack).not.toBeNull();
    expect(stack!.hasAttribute('data-q-dialog-open')).toBe(false);
    expect(stack!.hasAttribute('data-q-toast-docked')).toBe(false);
    const liftPx = Number.parseFloat(stack!.style.getPropertyValue('--q-toast-lift'));
    expect(liftPx).toBeGreaterThan(52);
  });
});
