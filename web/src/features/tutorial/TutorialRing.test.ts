import { describe, expect, it } from 'vitest';
import { chooseRing, type RingModal, splitShadowLayers } from './TutorialRing';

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

describe('splitShadowLayers', () => {
  it('splits multi-layer Halo shadows without breaking commas inside rgba()', () => {
    expect(splitShadowLayers('none')).toEqual([]);
    expect(
      splitShadowLayers(
        'rgba(154, 28, 35, 0.72) 0px 0px 0px 3px, rgba(154, 28, 35, 0.22) 0px 0px 4px 3px',
      ),
    ).toEqual([
      'rgba(154, 28, 35, 0.72) 0px 0px 0px 3px',
      'rgba(154, 28, 35, 0.22) 0px 0px 4px 3px',
    ]);
  });
});
