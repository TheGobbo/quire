// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished } from 'vitest';
import { useRangeSelection } from './useRangeSelection';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('applies the target state in either direction only across selectable IDs in the current view', () => {
  const root = createRoot(document.createElement('div'));
  onTestFinished(() => act(() => root.unmount()));
  let selection!: ReturnType<typeof useRangeSelection<number>>;
  function List({ ids, scope }: { ids: number[]; scope: number }) {
    selection = useRangeSelection(ids, scope);
    return null;
  }
  const show = (ids: number[], scope = 0) => act(() => root.render(<List ids={ids} scope={scope} />));
  const shift = { shiftKey: true };
  show([4, 1, 3, 9]);
  expect(selection.range(4, true, shift).ids).toEqual([4]);
  const add = selection.range(9, true, shift);
  expect(add.update([2])).toEqual(new Set([2, 4, 1, 3, 9]));
  show([4, 1, 9]);
  const remove = selection.range(4, false, shift);
  expect(remove.update(add.update([2]))).toEqual(new Set([2, 3]));
  show([1, 3, 9]);
  expect(selection.range(9, true, shift).ids).toEqual([9]);
  expect(selection.range(1, true, shift).ids).toEqual([1, 3, 9]);
  show([1, 3, 9], 1);
  expect(selection.range(9, true, shift).ids).toEqual([9]);
  selection.resetAnchor();
  expect(selection.range(1, true, shift).ids).toEqual([1]);
  expect(selection.range(9, true).ids).toEqual([9]);
});
