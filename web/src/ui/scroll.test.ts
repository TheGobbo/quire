import { describe, expect, it } from 'vitest';
import {
  createWheelNotchAccumulator,
  createWheelRest,
  type CtrlWheelEventLike,
  ctrlWheelDirection,
  normalizeWheelDeltaY,
  plainWheelDirection,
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
  it('rests only once the pointer has stayed on the field for the rest time', () => {
    const rest = createWheelRest(350);
    expect(rest.restsAt(10_000)).toBe(false);
    rest.enter(1000);
    expect(rest.restsAt(1349)).toBe(false);
    expect(rest.restsAt(1350)).toBe(true);
    rest.leave();
    expect(rest.restsAt(5000)).toBe(false);
  });

  it('starts the rest over whenever the page scrolls under the pointer', () => {
    const rest = createWheelRest(350);
    rest.enter(1000);
    expect(rest.scrolled(1300)).toBe(true);
    expect(rest.restsAt(1400)).toBe(false);
    expect(rest.restsAt(1650)).toBe(true);
  });

  it('ignores scrolling while the pointer is off the field', () => {
    const rest = createWheelRest(350);
    expect(rest.scrolled(1000)).toBe(false);
    expect(rest.restsAt(5000)).toBe(false);
  });
});

