import { describe, expect, it } from 'vitest';
import { chooseRing, type RingModal } from './TutorialRing';

const modal = (inside: readonly string[], confirmation: boolean): RingModal<string> => ({
  contains: (el) => inside.includes(el),
  confirmation,
  exit: () => 'modal-primary',
});

describe('chooseRing', () => {
  it('rings the row target while no modal is open', () => {
    expect(chooseRing('row-target', null)).toBe('row-target');
    expect(chooseRing(null, null)).toBeNull();
  });

  it("moves to a plain dialog's exit while the dialog hides the target", () => {
    const dialog = modal(['modal-primary', 'field'], false);
    expect(chooseRing('row-target', dialog)).toBe('modal-primary');
    expect(chooseRing(null, dialog)).toBe('modal-primary');
    expect(chooseRing('field', dialog)).toBe('field');
  });

  it('never rings a confirmation the row did not ask for, nor its destructive primary', () => {
    const confirm = modal(['modal-primary', 'modal-cancel'], true);
    expect(chooseRing('row-target', confirm)).toBeNull();
    expect(chooseRing(null, confirm)).toBeNull();
    // A row that asks for a control inside the confirmation still gets it.
    expect(chooseRing('modal-cancel', confirm)).toBe('modal-cancel');
  });
});
