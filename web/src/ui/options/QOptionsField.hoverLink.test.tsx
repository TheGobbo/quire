// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QOptionsDialog } from './QOptionsDialog';
import type { OptionsBoundsMap, OptionsControlKind, OptionsFieldDef } from './optionsTypes';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Values = Record<string, unknown>;

const BOUNDS: OptionsBoundsMap = { number: { min: 0, max: 10, default: 1 }, slider: { min: 0, max: 10, default: 1 } };

/** A pointer press: focus lands on the control, then its click. */
function press(el: HTMLElement) {
  el.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'mouse' }));
  el.focus();
  el.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerType: 'mouse' }));
  el.click();
}

/** One field per control kind, each linked to its own preview part, with the inputs that commit a change. */
const CASES: { field: OptionsFieldDef<Values>; commit: ((row: HTMLElement) => void)[] }[] = [
  {
    field: { id: 'select', label: 'Select', control: 'select', part: 'select', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] },
    commit: [
      (row) => {
        const trigger = row.querySelector<HTMLElement>('[role="combobox"]')!;
        trigger.focus();
        trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
      },
      () => press([...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === 'B')!),
    ],
  },
  {
    field: { id: 'number', label: 'Number', control: 'number', part: 'number' },
    commit: [(row) => press(row.querySelectorAll<HTMLElement>('button')[0]!)],
  },
  {
    field: { id: 'segment', label: 'Segment', control: 'segment', part: 'segment', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] },
    commit: [(row) => press(row.querySelectorAll<HTMLElement>('[role="radio"]')[1]!)],
  },
  {
    field: { id: 'case', label: 'Case', control: 'case', part: 'case' },
    commit: [(row) => press(row.querySelectorAll<HTMLElement>('[role="radio"]')[1]!)],
  },
  {
    field: { id: 'switch', label: 'Switch', control: 'switch', part: 'switch' },
    commit: [(row) => press(row.querySelector<HTMLElement>('[role="switch"]')!)],
  },
  {
    field: { id: 'slider', label: 'Slider', control: 'slider', part: 'slider' },
    commit: [(row) => {
      const input = row.querySelector<HTMLInputElement>('input[type="range"]')!;
      input.focus();
      input.value = '5';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    }],
  },
  {
    field: {
      id: 'chips',
      label: 'Chips',
      control: 'chips',
      chips: [{ id: 'chip', label: 'Chip', part: 'chips', pressed: (v) => Boolean(v.chip), onToggle: (on) => ({ chip: on }) }],
    },
    commit: [(row) => press(row.querySelector<HTMLElement>('button')!)],
  },
];

function Harness() {
  const [values, setValues] = useState<Values>({ select: 'a', number: 1, segment: 'a', case: 'as_written', switch: false, slider: 1 });
  return (
    <QOptionsDialog<Values>
      open
      onOpenChange={() => {}}
      title="Options"
      bounds={BOUNDS}
      sections={[{ id: 'main', label: 'Main', items: CASES.map((c) => c.field) }]}
      values={values}
      onChange={(patch) => setValues((prev) => ({ ...prev, ...patch }))}
      preview={{ ariaLabel: 'Preview', stageTestId: 'stage', views: [{ id: 'page', label: 'Page' }], render: () => ({ figure: <div /> }) }}
    />
  );
}

const link = () => document.querySelector('[data-testid="stage"]')!.getAttribute('data-active-link');
const move = (el: Element, travel: number) =>
  el.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, movementX: travel, movementY: travel }));
const leave = (el: Element) =>
  el.dispatchEvent(new MouseEvent('mouseout', { bubbles: true, relatedTarget: document.body }));

describe('options row preview links after a committed change', () => {
  let root: Root | null = null;
  afterEach(() => {
    act(() => root?.unmount());
    root = null;
    document.body.innerHTML = '';
  });

  it.each(CASES.map((c) => [c.field.control as OptionsControlKind, c] as const))(
    '%s: a travelled pointer move links the part, a still one does not, and leaving unlinks it',
    async (kind, { commit }) => {
      const host = document.body.appendChild(document.createElement('div'));
      root = createRoot(host);
      await act(async () => root!.render(<Harness />));
      const row = document.querySelector<HTMLElement>(`[data-field="${kind}"]`)!;
      const target = kind === 'chips' ? row.querySelector<HTMLElement>('[data-part="chips"]')! : row;

      act(() => move(target, 4));
      expect(link()).toBe(kind);
      for (const step of commit) await act(async () => step(row));
      // The control keeps focus after the choice. Whatever the change left linked stays as it was.
      expect(row.contains(document.activeElement)).toBe(true);
      const afterChange = link();
      expect([null, kind]).toContain(afterChange);

      act(() => move(target, 0));
      expect(link()).toBe(afterChange);
      act(() => move(target, 4));
      expect(link()).toBe(kind);
      act(() => leave(target));
      expect(link()).toBe(afterChange);
      act(() => move(target, -4));
      expect(link()).toBe(kind);
    },
  );
});
