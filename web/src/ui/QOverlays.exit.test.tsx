// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QButton } from './QButton';
import { dialogExitButton, QDialog } from './QOverlays';
import { QSelect } from './QSelect';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('native editing history', () => {
  it('keeps composition, AltGr and field shortcuts available inside a modal', () => {
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    const field = document.createElement('textarea');
    dialog.appendChild(field);
    const press = (modifiers: KeyboardEventInit = {}) => document.activeElement!.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true, cancelable: true, ...modifiers }),
    );
    expect(press()).toBe(true);
    document.body.appendChild(dialog);
    try {
      expect(press()).toBe(false);
      expect(press({ isComposing: true })).toBe(true);
      expect(press({ altKey: true })).toBe(true);
      field.focus();
      expect(press()).toBe(true);
    } finally {
      dialog.remove();
    }
  });

  it.each(['historyUndo', 'historyRedo'])('keeps %s inside active fields', (inputType) => {
    const host = document.createElement('div');
    host.innerHTML = '<div inert><textarea></textarea></div><div role="dialog"><input /></div>';
    document.body.appendChild(host);
    const editor = host.querySelector('textarea')!;
    const field = host.querySelector('input')!;
    const edit = (el: HTMLElement, type: string) =>
      el.dispatchEvent(new InputEvent('beforeinput', { inputType: type, bubbles: true, cancelable: true }));
    try {
      field.focus();
      expect(edit(field, inputType)).toBe(true);
      expect(edit(editor, inputType)).toBe(false);
      expect(edit(editor, 'insertText')).toBe(true);
      editor.parentElement!.removeAttribute('inert');
      expect(edit(editor, inputType)).toBe(true);
    } finally {
      host.remove();
    }
  });
});

it('a pending dialog clears an armed discard without removing the unload guard', () => {
  const host = document.createElement('div');
  document.body.appendChild(host);
  const root = createRoot(host);
  const discard = vi.fn();
  const leave = vi.fn();
  const change = vi.fn();
  const render = (pending: boolean) => act(() => {
    root.render(
      <QDialog
        open
        title="Chapters"
        onOpenChange={change}
        dismissDisabled={pending}
        dirtyGuard={{
          dirty: true, message: 'Discard?', keepLabel: 'Keep', discardLabel: 'Discard', onDiscard: discard,
        }}
      >
        {({ requestCloseAnd }) => (
          <button id="leave" onClick={() => requestCloseAnd(leave)}>Leave</button>
        )}
      </QDialog>,
    );
  });
  const prompt = () => document.querySelector<HTMLElement>('[data-testid="dialog-dirty-discard"]');
  try {
    render(false);
    act(() => document.getElementById('leave')!.click());
    expect(prompt()).not.toBeNull();
    render(true);
    expect(prompt()).toBeNull();
    expect(window.dispatchEvent(new Event('beforeunload', { cancelable: true }))).toBe(false);
    act(() => document.getElementById('leave')!.click());
    expect(prompt()).toBeNull();
    render(false);
    expect(prompt()).toBeNull();
    act(() => document.querySelector<HTMLElement>('[data-q-dialog-dismiss]')!.click());
    act(() => prompt()!.click());
    expect(discard).toHaveBeenCalledOnce();
    expect(change).toHaveBeenCalledExactlyOnceWith(false);
    expect(leave).not.toHaveBeenCalled();
  } finally {
    act(() => root.unmount());
    host.remove();
  }
});

it.each(['remounted', 'disabled', 'missing', 'new focus'])(
  'Keep editing restores the guarded action only when it is usable (%s)',
  (state) => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    const submit = vi.fn();
    const render = (changed: boolean) => act(() => {
      root.render(
        <QDialog
          open
          title="Chapters"
          onOpenChange={vi.fn()}
          dirtyGuard={{ dirty: true, message: 'Discard?', keepLabel: 'Keep', discardLabel: 'Discard' }}
          footer={({ requestGuard }) => !(changed && state === 'missing') && (
            <QButton
              testId="refresh"
              dialogDismiss={state === 'disabled'}
              disabled={changed && state === 'disabled'}
              onClick={() => requestGuard(submit)}
            >
              Refresh
            </QButton>
          )}
        >
          <input id="draft" />
          <input id="another" />
        </QDialog>,
      );
    });
    const find = (id: string) => document.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`);
    try {
      render(false);
      const original = find('refresh')!;
      act(() => {
        original.focus();
        original.click();
      });
      expect(original.isConnected).toBe(false);
      render(true);
      expect(find('refresh')).toBeNull();
      act(() => {
        find('dialog-dirty-keep')!.click();
        if (state === 'new focus') document.getElementById('another')!.focus();
      });
      const expected = state === 'remounted' ? find('refresh')
        : document.getElementById(state === 'new focus' ? 'another' : 'draft');
      expect(document.activeElement).toBe(expected);
      expect(submit).not.toHaveBeenCalled();
    } finally {
      act(() => root.unmount());
      host.remove();
    }
  },
);

describe('dialogExitButton dismiss restriction', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  const makeBox = (el: HTMLElement) => {
    el.getBoundingClientRect = () =>
      ({ left: 0, top: 0, right: 80, bottom: 32, width: 80, height: 32, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
  };

  it('picks only explicit dialogDismiss footer buttons and never rings primary submit actions', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    act(() => {
      root.render(
        <div role="dialog" data-q-slot="dialog">
          <button type="button" data-q-dialog-dismiss="" data-testid="header-x">
            X
          </button>
          <div data-q-dialog-footer="">
            <QButton variant="secondary" dialogDismiss testId="footer-cancel" onClick={() => {}}>
              Cancel
            </QButton>
            <QButton variant="primary" testId="footer-apply" onClick={() => {}}>
              Apply
            </QButton>
          </div>
        </div>,
      );
    });

    const dialog = host.querySelector('[role="dialog"]')!;
    dialog.querySelectorAll<HTMLElement>('button').forEach(makeBox);
    // Header dismiss stays uniquely queryable by [data-q-dialog-dismiss], while footer exit carries data-q-dialog-exit.
    expect(dialog.querySelectorAll('[data-q-dialog-dismiss]')).toHaveLength(1);
    expect(dialog.querySelectorAll('[data-q-dialog-exit]')).toHaveLength(1);
    expect(dialogExitButton(dialog)?.getAttribute('data-testid')).toBe('footer-cancel');

    // When a dialog footer holds only a submit button (no dialogDismiss), fall back to header X.
    act(() => {
      root.render(
        <div role="dialog" data-q-slot="dialog">
          <button type="button" data-q-dialog-dismiss="" data-testid="header-x">
            X
          </button>
          <div data-q-dialog-footer="">
            <QButton variant="primary" testId="footer-submit" onClick={() => {}}>
              Save
            </QButton>
          </div>
        </div>,
      );
    });
    const dialog2 = host.querySelector('[role="dialog"]')!;
    dialog2.querySelectorAll<HTMLElement>('button').forEach(makeBox);
    expect(dialogExitButton(dialog2)?.getAttribute('data-testid')).toBe('header-x');

    act(() => root.unmount());
  });
});

describe('QSelect userText prop', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('marks user-named selects with data-q-user-text and preserves full selected text in the tip', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    act(() => {
      root.render(
        <QSelect
          label="Body font"
          title="Choose book font"
          value="custom"
          userText
          testId="select-font"
          options={[{ value: 'custom', label: 'EB Garamond Premier Pro Display Condensed' }]}
          onChange={() => {}}
        />,
      );
    });

    const trigger = host.querySelector<HTMLElement>('[data-testid="select-font"]');
    expect(trigger).not.toBeNull();
    expect(trigger!.hasAttribute('data-q-user-text')).toBe(true);
    expect(trigger!.closest('[data-q-slot="select"]')?.getAttribute('data-q-tip')).toContain(
      'EB Garamond Premier Pro Display Condensed',
    );

    act(() => root.unmount());
  });
});
