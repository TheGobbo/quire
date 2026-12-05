import { describe, expect, it } from 'vitest';
import { type QSelectOption, stepSelectOption } from './QSelect';

const OPTS: readonly QSelectOption<'a' | 'b' | 'c' | 'd'>[] = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Beta', disabled: true },
  { value: 'c', label: 'Gamma' },
  { value: 'd', label: 'Delta' },
];

describe('stepSelectOption', () => {
  it('steps one enabled option in direction and skips disabled options', () => {
    expect(stepSelectOption(OPTS, 'a', 1)).toBe('c');
    expect(stepSelectOption(OPTS, 'c', 1)).toBe('d');
    expect(stepSelectOption(OPTS, 'd', -1)).toBe('c');
    expect(stepSelectOption(OPTS, 'c', -1)).toBe('a');
  });

  it('clamps at ends without wrapping around', () => {
    expect(stepSelectOption(OPTS, 'a', -1)).toBeNull();
    expect(stepSelectOption(OPTS, 'd', 1)).toBeNull();
  });

  it('handles disabled boundary options cleanly', () => {
    const edgeDisabled: readonly QSelectOption<'a' | 'b' | 'c'>[] = [
      { value: 'a', label: 'Alpha', disabled: true },
      { value: 'b', label: 'Beta' },
      { value: 'c', label: 'Gamma', disabled: true },
    ];
    expect(stepSelectOption(edgeDisabled, 'b', -1)).toBeNull();
    expect(stepSelectOption(edgeDisabled, 'b', 1)).toBeNull();
    expect(stepSelectOption(edgeDisabled, 'a', 1)).toBe('b');
    expect(stepSelectOption(edgeDisabled, 'c', -1)).toBe('b');
  });

  it('picks first or last enabled option when current value is not in options', () => {
    expect(stepSelectOption(OPTS, 'missing' as 'a', 1)).toBe('a');
    expect(stepSelectOption(OPTS, 'missing' as 'a', -1)).toBe('d');
    expect(stepSelectOption([], 'a', 1)).toBeNull();
    expect(stepSelectOption([{ value: 'a', label: 'A', disabled: true }], 'a', 1)).toBeNull();
  });
});
