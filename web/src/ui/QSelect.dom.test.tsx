// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QSelect, type QSelectOption } from './QSelect';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OPTIONS: readonly QSelectOption[] = [
  { value: 'standard', label: 'Standard' },
  { value: 'booklet', label: 'Single Booklet', hint: 'All sheets nest in one signature.', group: 'Sewn' },
  { value: 'perfect', label: 'Perfect Bound', hint: 'One folded sheet per signature.', group: 'Glued' },
  { value: 'custom', label: 'Custom', group: 'Glued' },
];

describe('QSelect option hints', () => {
  let root: Root | null = null;
  afterEach(() => {
    act(() => root?.unmount());
    root = null;
    document.body.innerHTML = '';
  });

  it.each(OPTIONS.map((o) => [o.value] as const))(
    'with %s selected, a hint describes its own option and leaves names, trigger text and sizing to the labels',
    async (selected) => {
      root = createRoot(document.body.appendChild(document.createElement('div')));
      await act(async () =>
        root!.render(<QSelect value={selected} onChange={() => {}} ariaLabel="Binding" fitOptions options={OPTIONS} />),
      );
      const trigger = document.querySelector<HTMLElement>('[role="combobox"]')!;
      const label = OPTIONS.find((o) => o.value === selected)!.label;
      const sizer = [...trigger.querySelectorAll('[data-label]')].map((el) => el.getAttribute('data-label'));
      expect(sizer).toEqual(OPTIONS.map((o) => o.label));
      expect(trigger.textContent).toBe(label);

      await act(async () => {
        trigger.focus();
        trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
      });
      const rows = [...document.querySelectorAll<HTMLElement>('[role="option"]')];
      expect(rows).toHaveLength(OPTIONS.length);
      OPTIONS.forEach((option, i) => {
        const row = rows[i];
        const describedBy = row.getAttribute('aria-describedby');
        if (!option.hint) {
          expect(describedBy).toBeNull();
          expect(row.textContent).toBe(option.label);
          return;
        }
        expect(row.getAttribute('aria-label')).toBe(option.label);
        expect(row.contains(document.getElementById(describedBy!))).toBe(true);
        expect(document.getElementById(describedBy!)!.textContent).toBe(option.hint);
      });
      expect(trigger.textContent).toBe(label);
    },
  );
});
