// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QButton } from './QButton';
import { dialogExitButton } from './QOverlays';
import { QSelect } from './QSelect';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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
