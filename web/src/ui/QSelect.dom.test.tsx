// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QSelect, type QSelectOption } from './QSelect';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OPTIONS: readonly QSelectOption[] = [
  { value: 'standard', label: 'Standard' },
  { value: 'booklet', label: 'Single Booklet', note: 'All sheets nest in one signature.', group: 'Sewn' },
  { value: 'perfect', label: 'Perfect Bound', note: 'One folded sheet per signature.', group: 'Glued' },
  { value: 'custom', label: 'Custom', group: 'Glued' },
];
const TITLE = 'Binding preset.';

describe('QSelect option notes', () => {
  let root: Root | null = null;
  afterEach(() => {
    act(() => root?.unmount());
    root = null;
    document.body.innerHTML = '';
  });

  async function render(value: string, userText = false) {
    root ??= createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () =>
      root!.render(
        <QSelect value={value} onChange={() => {}} ariaLabel="Binding" title={TITLE} userText={userText} fitOptions options={OPTIONS} />,
      ),
    );
    const field = document.querySelector<HTMLElement>('[data-q-slot="select"]')!;
    const trigger = field.querySelector<HTMLElement>('[role="combobox"]')!;
    const describedBy = trigger.getAttribute('aria-describedby');
    return {
      tip: field.getAttribute('data-q-tip') ?? '',
      trigger,
      description: describedBy ? document.getElementById(describedBy)?.textContent ?? null : null,
    };
  }

  it('adds a note to the field help and the description only while its own option is selected', async () => {
    for (const selected of OPTIONS) {
      for (const userText of [false, true]) {
        const { tip, trigger, description } = await render(selected.value, userText);
        const where = `${selected.value}${userText ? ' as user text' : ''}`;
        expect(tip.startsWith(TITLE), where).toBe(true);
        if (userText) expect(tip, where).toContain(`${TITLE} · ${selected.label}`);
        for (const other of OPTIONS) {
          if (!other.note) continue;
          expect(tip.includes(other.note), `${where}: ${other.value}`).toBe(other === selected);
        }
        expect(description, where).toBe(selected.note ?? null);
        expect(trigger.textContent, where).toBe(selected.label);
      }
    }
  });

  it('shows only option names in the open list', async () => {
    const { trigger } = await render('booklet');
    await act(async () => {
      trigger.focus();
      trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    });
    const rows = [...document.querySelectorAll<HTMLElement>('[role="option"]')];
    expect(rows.map((row) => row.textContent)).toEqual(OPTIONS.map((o) => o.label));
    for (const row of rows) expect(row.getAttribute('aria-describedby')).toBeNull();
  });
});
