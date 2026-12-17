// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { QOptionsDialog } from './QOptionsDialog';
import type { OptionsBoundsMap, OptionsControlKind, OptionsFieldDef } from './optionsTypes';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Values = Record<string, unknown>;

const BOUNDS: OptionsBoundsMap = { number: { min: 0, max: 10, default: 1 }, slider: { min: 0, max: 10, default: 1 } };

type Input = 'mouse' | 'key';

/** A press by mouse (focus lands on the control, then its click) or by key (a focused control's click). */
function press(el: HTMLElement, by: Input) {
  if (by === 'key') {
    el.focus();
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    el.click();
    return;
  }
  el.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'mouse' }));
  el.focus();
  el.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerType: 'mouse' }));
  el.click();
}

/** One field per control kind, each linked to its own preview part, with the inputs that commit a change. */
const CASES: { field: OptionsFieldDef<Values>; commit: ((row: HTMLElement, by: Input) => void)[] }[] = [
  {
    field: { id: 'select', label: 'Select', control: 'select', part: 'select', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] },
    commit: [
      (row) => {
        const trigger = row.querySelector<HTMLElement>('[role="combobox"]')!;
        trigger.focus();
        trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
      },
      (_row, by) => press([...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent === 'B')!, by),
    ],
  },
  {
    field: { id: 'number', label: 'Number', control: 'number', part: 'number' },
    commit: [(row, by) => press(row.querySelectorAll<HTMLElement>('button')[0]!, by)],
  },
  {
    field: { id: 'segment', label: 'Segment', control: 'segment', part: 'segment', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] },
    commit: [(row, by) => press(row.querySelectorAll<HTMLElement>('[role="radio"]')[1]!, by)],
  },
  {
    field: { id: 'case', label: 'Case', control: 'case', part: 'case' },
    commit: [(row, by) => press(row.querySelectorAll<HTMLElement>('[role="radio"]')[1]!, by)],
  },
  {
    field: { id: 'switch', label: 'Switch', control: 'switch', part: 'switch' },
    commit: [(row, by) => press(row.querySelector<HTMLElement>('[role="switch"]')!, by)],
  },
  {
    field: { id: 'slider', label: 'Slider', control: 'slider', part: 'slider' },
    commit: [(row, by) => {
      const input = row.querySelector<HTMLInputElement>('input[type="range"]')!;
      // The press or key marks how the change came; the value then moves as a drag or arrow would.
      input.dispatchEvent(by === 'mouse'
        ? new PointerEvent('pointerdown', { bubbles: true, pointerType: 'mouse' })
        : new KeyboardEvent('keydown', { key: 'Shift', bubbles: true }));
      input.focus();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '5');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
      expect(row.querySelector('[data-q-slot="slider"]')!.textContent).toBe('5');
    }],
  },
  {
    field: {
      id: 'chips',
      label: 'Chips',
      control: 'chips',
      chips: [{ id: 'chip', label: 'Chip', part: 'chips', pressed: (v) => Boolean(v.chip), onToggle: (on) => ({ chip: on }) }],
    },
    commit: [(row, by) => press(row.querySelector<HTMLElement>('button')!, by)],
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

  async function mount(kind: OptionsControlKind) {
    root = createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () => root!.render(<Harness />));
    const row = document.querySelector<HTMLElement>(`[data-field="${kind}"]`)!;
    return { row, target: kind === 'chips' ? row.querySelector<HTMLElement>('[data-part="chips"]')! : row };
  }

  it.each(CASES.map((c) => [c.field.control as OptionsControlKind, c] as const))(
    '%s: after a mouse change the part is linked only while the pointer is over the row',
    async (kind, { commit }) => {
      const { row, target } = await mount(kind);
      act(() => move(target, 4));
      expect(link()).toBe(kind);
      for (const step of commit) await act(async () => step(row, 'mouse'));
      expect(row.contains(document.activeElement)).toBe(true);
      // A choice in a list that opens outside the row leaves the pointer elsewhere.
      const afterChange = link();
      expect(afterChange).toBe(kind === 'select' ? null : kind);
      act(() => move(target, 0));
      expect(link()).toBe(afterChange);
      act(() => move(target, 4));
      expect(link()).toBe(kind);
      act(() => leave(target));
      expect(link()).toBeNull();
      act(() => move(target, -4));
      expect(link()).toBe(kind);
      act(() => leave(target));
      expect(link()).toBeNull();
    },
  );

  it.each(CASES.map((c) => [c.field.control as OptionsControlKind, c] as const))(
    '%s: after a change by key only a switch or chip keeps its link with focus, and hover adds none after leaving',
    async (kind, { commit }) => {
      const { row, target } = await mount(kind);
      for (const step of commit) await act(async () => step(row, 'key'));
      expect(row.contains(document.activeElement)).toBe(true);
      const withFocus = kind === 'switch' || kind === 'chips' ? kind : null;
      expect(link()).toBe(withFocus);
      act(() => move(target, 4));
      expect(link()).toBe(kind);
      act(() => leave(target));
      expect(link()).toBe(withFocus);
    },
  );
});
