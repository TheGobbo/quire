// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest';
import { chooseRing, resolveRingTarget, ringRadius, type RingModal } from './TutorialRing';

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

it('keeps guide actions accessible beside a modal and yields to every confirmation', () => {
  const host = document.createElement('div');
  host.innerHTML = `
    <section data-tutorial-guide data-q-persistent-overlay>
      <button data-tutorial-target="next"></button>
    </section>
    <button data-tutorial-target="behind"></button>
    <div role="dialog">
      <button data-q-dialog-dismiss></button>
      <button data-tutorial-target="requested"></button>
    </div>
  `;
  for (const el of host.querySelectorAll<HTMLElement>('*')) {
    el.getBoundingClientRect = () => new DOMRect(0, 0, 80, 32);
  }
  document.body.appendChild(host);
  try {
    const dialog = host.querySelector('[role="dialog"]')!;
    const close = dialog.querySelector('[data-q-dialog-dismiss]');
    expect(resolveRingTarget(['next'])).toBe(host.querySelector('section button'));
    expect(resolveRingTarget(['behind'])).toBe(close);
    for (const [attribute, value] of [['role', 'alertdialog'], ['data-q-confirm', 'true']]) {
      dialog.setAttribute(attribute, value);
      expect(resolveRingTarget(['next'])).toBeNull();
      expect(resolveRingTarget(['behind'])).toBeNull();
      expect(resolveRingTarget(['requested'])).toBe(dialog.lastElementChild);
      dialog.setAttribute('role', 'dialog');
    }
  } finally {
    host.remove();
  }
});

/** Parses `ringRadius` output back to [x, y] per corner, in CSS order. */
function corners(radius: string): [number, number][] {
  const [xs, ys = xs] = radius.split('/').map((half) => half.trim().split(/\s+/).map(Number.parseFloat));
  return xs.map((x, i) => [x, ys[i] ?? x]);
}

describe('ringRadius', () => {
  const target = { left: 100, top: 50, right: 220, bottom: 82 };
  const pad = 4;
  const ring = { left: 96, top: 46, width: 128, height: 40 };

  it('keeps every corner concentric with the target: its used radius plus the ring inset, square stays square', () => {
    // [computed radius, used x, used y] on the 120 x 32 target.
    const cases: [string, number, number][] = [
      ['0px', 0, 0],
      ['4px', 4, 4],
      ['6px', 6, 6],
      ['10px', 10, 10],
      ['16px', 16, 16],
      // A pill radius is scaled down to half the short side, as CSS does.
      ['9999px', 16, 16],
      // A percentage resolves per axis: an ellipse on a wide box.
      ['50%', 60, 16],
      ['8px 4px', 8, 4],
    ];
    for (const [value, usedX, usedY] of cases) {
      for (const [x, y] of corners(ringRadius(target, ring, [value, value, value, value]))) {
        expect(x, value).toBeCloseTo(usedX === 0 ? 0 : usedX + pad, 1);
        expect(y, value).toBeCloseTo(usedY === 0 ? 0 : usedY + pad, 1);
        // Never wider than half the ring, so the outline never pinches.
        expect(x).toBeLessThanOrEqual(ring.width / 2 + 0.01);
        expect(y).toBeLessThanOrEqual(ring.height / 2 + 0.01);
      }
    }
  });

  it('follows each corner on its own, and the inset on each side when the ring is clamped at an edge', () => {
    const mixed = corners(ringRadius(target, ring, ['8px', '0px', '2px', '12px']));
    expect(mixed).toEqual([
      [12, 12],
      [0, 0],
      [6, 6],
      [16, 16],
    ]);
    // Clamped at the left window edge: the ring starts at the target, so the left corners only
    // grow vertically.
    const clamped = { left: 100, top: 46, width: 124, height: 40 };
    expect(corners(ringRadius(target, clamped, ['8px', '8px', '8px', '8px']))[0]).toEqual([8, 12]);
  });
});
