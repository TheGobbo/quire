import { describe, expect, it } from 'vitest';
import {
  createWheelNotchAccumulator,
  createWheelRest,
  type CtrlWheelEventLike,
  ctrlWheelDirection,
  normalizeWheelDeltaY,
  plainWheelDirection,
  scrollMovesField,
} from './scroll';

const wheel = (over: Partial<CtrlWheelEventLike>): CtrlWheelEventLike => ({
  ctrlKey: true,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  deltaX: 0,
  deltaY: 0,
  deltaMode: 0,
  ...over,
});

describe('ctrlWheelDirection', () => {
  it('returns -1 for Ctrl+wheel up and 1 for Ctrl+wheel down', () => {
    expect(ctrlWheelDirection(wheel({ deltaY: -120 }))).toBe(-1);
    expect(ctrlWheelDirection(wheel({ deltaY: 120 }))).toBe(1);
    expect(ctrlWheelDirection(wheel({ deltaX: 10, deltaY: -40 }))).toBe(-1);
  });

  it('ignores non-Ctrl, extra modifiers, zero deltaY, and horizontal-dominant scrolls', () => {
    expect(ctrlWheelDirection(wheel({ ctrlKey: false, deltaY: -120 }))).toBe(0);
    expect(ctrlWheelDirection(wheel({ metaKey: true, deltaY: -120 }))).toBe(0);
    expect(ctrlWheelDirection(wheel({ altKey: true, deltaY: -120 }))).toBe(0);
    expect(ctrlWheelDirection(wheel({ shiftKey: true, deltaY: -120 }))).toBe(0);
    expect(ctrlWheelDirection(wheel({ deltaY: 0 }))).toBe(0);
    expect(ctrlWheelDirection(wheel({ deltaX: 80, deltaY: 20 }))).toBe(0);
  });
});

describe('createWheelNotchAccumulator', () => {
  it('steps once per discrete notch at 100%, 125% (96px), and 200% zoom across wheel modes', () => {
    const acc = createWheelNotchAccumulator(80, 240, 16);
    // 100% zoom (120px) and 125% zoom (96px) discrete mouse notches step cleanly without double-jumping.
    for (let i = 0; i < 5; i += 1) {
      expect(acc.push(wheel({ deltaY: 120 }), 1000 + i * 50)).toBe(1);
    }
    for (let i = 0; i < 4; i += 1) {
      expect(acc.push(wheel({ deltaY: -96 }), 2000 + i * 350)).toBe(-1);
    }
    // Isolated 200% zoom (60px) or small macOS mouse click (24px) after idle still steps immediately.
    expect(acc.push(wheel({ deltaY: 60 }), 4000)).toBe(1);
    expect(acc.push(wheel({ deltaY: 24 }), 4500)).toBe(1);
    // Line and page modes normalize cleanly.
    expect(normalizeWheelDeltaY({ deltaY: -3, deltaMode: 1 })).toBe(-102);
    expect(acc.push(wheel({ deltaY: -3, deltaMode: 1 }), 5000)).toBe(-1);
    expect(acc.push(wheel({ deltaY: 1, deltaMode: 2 }), 5050)).toBe(1);
  });

  it('holds tiny trackpad pinch ticks until threshold and resets on direction reversal or idle', () => {
    const acc = createWheelNotchAccumulator(80, 240, 16);
    // Small trackpad pinch ticks (< 16px) never trigger accidental single-frame steps.
    expect(acc.push(wheel({ deltaY: -6 }), 100)).toBe(0);
    expect(acc.push(wheel({ deltaY: -6 }), 116)).toBe(0);
    expect(acc.push(wheel({ deltaY: -10 }), 132)).toBe(0);
    // Sustained pinch crossing 80px steps once and carries remainder.
    expect(acc.push(wheel({ deltaY: -30 }), 150)).toBe(0);
    expect(acc.push(wheel({ deltaY: -35 }), 166)).toBe(-1);
    // Reversing direction clears partial remainder.
    expect(acc.push(wheel({ deltaY: 50 }), 180)).toBe(0);
    // Idle gap resets the partial accumulator; a small tick after idle still accumulates from 0.
    expect(acc.push(wheel({ deltaY: 10 }), 600)).toBe(0);
    expect(acc.push(wheel({ deltaY: 75 }), 640)).toBe(1);
  });
});

describe('plainWheelDirection', () => {
  it('reads a vertical wheel with no modifier and ignores every modified or sideways gesture', () => {
    const plain = (over: Partial<CtrlWheelEventLike>) => wheel({ ctrlKey: false, ...over });
    expect(plainWheelDirection(plain({ deltaY: -120 }))).toBe(-1);
    expect(plainWheelDirection(plain({ deltaY: 120 }))).toBe(1);
    expect(plainWheelDirection(plain({ ctrlKey: true, deltaY: -120 }))).toBe(0);
    expect(plainWheelDirection(plain({ metaKey: true, deltaY: -120 }))).toBe(0);
    expect(plainWheelDirection(plain({ altKey: true, deltaY: -120 }))).toBe(0);
    expect(plainWheelDirection(plain({ shiftKey: true, deltaY: -120 }))).toBe(0);
    expect(plainWheelDirection(plain({ deltaY: 0 }))).toBe(0);
    expect(plainWheelDirection(plain({ deltaX: 80, deltaY: 20 }))).toBe(0);
  });

  it('drives the notch accumulator for the plain wheel while Ctrl+wheel stays the default', () => {
    const plainAcc = createWheelNotchAccumulator(80, 240, 16, plainWheelDirection);
    expect(plainAcc.push(wheel({ ctrlKey: false, deltaY: -120 }), 1000)).toBe(-1);
    expect(plainAcc.push(wheel({ ctrlKey: true, deltaY: -120 }), 2000)).toBe(0);
    const ctrlAcc = createWheelNotchAccumulator(80, 240, 16);
    expect(ctrlAcc.push(wheel({ ctrlKey: false, deltaY: -120 }), 1000)).toBe(0);
    expect(ctrlAcc.push(wheel({ ctrlKey: true, deltaY: -120 }), 2000)).toBe(-1);
  });
});

describe('createWheelRest', () => {
  type Rest = ReturnType<typeof createWheelRest>;
  const mouse = (clientX: number, clientY = 100) => ({ pointerType: 'mouse', clientX, clientY });
  /** The mouse comes to `x` on the field after moving `px` across it; true if a rest began. */
  const travel = (rest: Rest, now: number, px = 6, x = 100) => {
    rest.pointerMove(mouse(x - px), now);
    return rest.pointerMove(mouse(x), now);
  };
  /** Plain wheel notches every `gapMs` from `from` to `to`; returns the times that stepped. */
  const rollFrom = (rest: Rest, from: number, to: number, gapMs = 50) => {
    const stepped: number[] = [];
    for (let now = from; now <= to; now += gapMs) if (rest.wheel(now)) stepped.push(now);
    return stepped;
  };

  it('steps once the mouse has travelled onto the field and then stayed still for the rest time', () => {
    const rest = createWheelRest(350, 3);
    expect(travel(rest, 1000)).toBe(true);
    expect(rest.restsAt(1349)).toBe(false);
    expect(rest.restsAt(1350)).toBe(true);
    expect(rollFrom(rest, 1400, 1600)).toEqual([1400, 1450, 1500, 1550, 1600]);
  });

  it('never rests without travel, so a field a scroll brought under a still pointer stays put', () => {
    const rest = createWheelRest(350, 3);
    // The hover update after a scroll lands where the pointer already was.
    rest.pointerMove(mouse(100), 1000);
    expect(rest.pointerMove(mouse(100), 1100)).toBe(false);
    expect(rest.wheel(10_000)).toBe(false);
  });

  it('ignores a jitter under the travel threshold, even long after the last notch', () => {
    const rest = createWheelRest(350, 3);
    expect(travel(rest, 1000)).toBe(true);
    expect(rest.wheel(1100)).toBe(false);
    // The mouse shifts a count or two as the finger leaves the wheel, then the user reads.
    expect(rest.pointerMove(mouse(101), 1200)).toBe(false);
    expect(rest.pointerMove(mouse(102), 1300)).toBe(false);
    expect(rest.wheel(5000)).toBe(false);
    // A real move afterwards hands the field the wheel again.
    expect(rest.pointerMove(mouse(106), 6000)).toBe(true);
    expect(rest.wheel(6400)).toBe(true);
  });

  it('never rests for touch, which has no wheel to hand over', () => {
    const rest = createWheelRest(350, 3);
    expect(rest.pointerMove({ pointerType: 'touch', clientX: 90, clientY: 100 }, 1000)).toBe(false);
    expect(rest.pointerMove({ pointerType: 'touch', clientX: 140, clientY: 100 }, 1000)).toBe(false);
    expect(rest.restsAt(5000)).toBe(false);
  });

  it('treats a wheel before the rest as a scroll and waits for the mouse to travel again', () => {
    const rest = createWheelRest(350, 3);
    travel(rest, 1000);
    expect(rest.wheel(1200)).toBe(false);
    expect(rest.restsAt(5000)).toBe(false);
    travel(rest, 6000, 6, 120);
    expect(rest.wheel(6400)).toBe(true);
  });

  it('never steps while the wheel rolls on after the sheet has bottomed out under the pointer', () => {
    const rest = createWheelRest(350, 3);
    // The mouse moved onto the field mid-scroll; the sheet stops scrolling, the wheel keeps going.
    travel(rest, 1000);
    expect(rollFrom(rest, 1100, 3000)).toEqual([]);
    // Touchpad inertia that outlives the scroll, with gaps longer than the rest, still never steps.
    expect(rollFrom(rest, 3500, 6000, 400)).toEqual([]);
  });

  it('ends the rest when a scroll moves the field or the pointer leaves, even after a pause', () => {
    const rest = createWheelRest(350, 3);
    travel(rest, 1000);
    rest.scrolled();
    expect(rest.wheel(2000)).toBe(false);
    travel(rest, 3000, 6, 140);
    expect(rest.wheel(3400)).toBe(true);
    rest.pointerLeave();
    expect(rest.wheel(3450)).toBe(false);
    // Travel before leaving does not count on the way back in.
    expect(rest.pointerMove(mouse(141), 4000)).toBe(false);
  });
});

describe('scrollMovesField', () => {
  const field = { name: 'field' };
  const holder = (holds: boolean) => ({ contains: (node: unknown) => holds && node === field });

  it('counts a scroll of the document or of a container holding the field', () => {
    expect(scrollMovesField(holder(true), field)).toBe(true);
  });

  it('ignores a scroll anywhere else, and targets that are not nodes', () => {
    expect(scrollMovesField(holder(false), field)).toBe(false);
    expect(scrollMovesField(null, field)).toBe(false);
    expect(scrollMovesField({}, field)).toBe(false);
  });
});
