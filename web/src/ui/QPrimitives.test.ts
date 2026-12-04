import { describe, expect, it } from 'vitest';
import { toastFooterLift } from './QPrimitives';

const box = (left: number, top: number, width: number, height: number) => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
});

describe('toastFooterLift', () => {
  // 1366x768: the stack at bottom-start, above the status bar.
  const stack = box(14, 618, 400, 112);

  it('keeps the usual place when no footer button is covered', () => {
    expect(toastFooterLift(stack, [], 768)).toBe(0);
    // Close and Save at the footer end, right of the stack.
    expect(toastFooterLift(stack, [box(1180, 680, 110, 32), box(1300, 680, 60, 32)], 768)).toBe(0);
    // A footer button above the stack, as in a short centered dialog.
    expect(toastFooterLift(stack, [box(380, 480, 120, 32)], 768)).toBe(0);
  });

  it('lifts the stack bottom 8px above the highest covered footer button', () => {
    // Reset Defaults at the footer start of a wide dialog.
    expect(toastFooterLift(stack, [box(80, 680, 130, 32)], 768)).toBe(768 - 680 + 8);
    // Wrapped footer: the lift clears the upper row too.
    expect(toastFooterLift(stack, [box(80, 690, 130, 32), box(80, 650, 130, 32)], 768)).toBe(768 - 650 + 8);
  });

  it('ignores buttons that only touch the stack edge', () => {
    expect(toastFooterLift(stack, [box(414, 680, 100, 32)], 768)).toBe(0);
    expect(toastFooterLift(stack, [box(80, 730, 100, 32)], 768)).toBe(0);
  });
});
