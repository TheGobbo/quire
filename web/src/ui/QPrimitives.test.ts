import { describe, expect, it } from 'vitest';
import { toastBottomSheetLift, toastFooterLaneWidth, toastFooterLift } from './QPrimitives';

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

describe('toastFooterLaneWidth', () => {
  // 390x844 phone sheet: single toast anchored at bottom-start beside a right-aligned Close button.
  const phoneStack = box(14, 790, 362, 46);

  it('returns the available start lane beside a right-aligned Close button on phones', () => {
    const closeBtn = box(315, 796, 59, 36);
    expect(toastFooterLaneWidth(phoneStack, [closeBtn], false)).toBe(315 - 14 - 8);
  });

  it('returns null when a button already sits near the start edge (e.g. Reset Defaults)', () => {
    const resetBtn = box(16, 796, 120, 36);
    const closeBtn = box(315, 796, 59, 36);
    expect(toastFooterLaneWidth(phoneStack, [resetBtn, closeBtn], false)).toBeNull();
  });

  it('returns null when no footer button sits in the stack vertical band', () => {
    // Centered dialog footer well above the bottom-anchored toast.
    const centeredFooterBtn = box(300, 580, 60, 32);
    expect(toastFooterLaneWidth(phoneStack, [centeredFooterBtn], false)).toBeNull();
  });

  it('measures from the right edge in RTL layouts', () => {
    const rtlStack = box(14, 790, 362, 46);
    const rtlCloseBtn = box(16, 796, 59, 36);
    expect(toastFooterLaneWidth(rtlStack, [rtlCloseBtn], true)).toBe(376 - 75 - 8);
  });
});

describe('toastBottomSheetLift (P5-14)', () => {
  it('returns 0 when no bottom sheet is visible', () => {
    expect(toastBottomSheetLift([], 48, 844)).toBe(0);
    expect(toastBottomSheetLift([{ top: 844, height: 0 }], 48, 844)).toBe(0);
  });

  it('lifts the stack 8px above the sheet resting top, even mid-entrance animation', () => {
    // 390x844 phone: 360px tall sheet resting at top=484, currently shifted +20px by entrance transform.
    expect(toastBottomSheetLift([{ top: 504, height: 360, bottomInset: 0 }], 48, 844)).toBe(
      360 + 8,
    );
    // Settled sheet at top=484 yields the same lift.
    expect(toastBottomSheetLift([{ top: 484, height: 360, bottomInset: 0 }], 48, 844)).toBe(
      360 + 8,
    );
  });

  it('accounts for keyboard bottom inset and clamps tall sheets inside the viewport', () => {
    expect(toastBottomSheetLift([{ top: 344, height: 300, bottomInset: 200 }], 48, 844)).toBe(
      500 + 8,
    );
    // Very tall sheet on a short 640px screen clamps so the 48px stack stays 8px below the top edge.
    expect(toastBottomSheetLift([{ top: 20, height: 620, bottomInset: 0 }], 48, 640)).toBe(
      640 - 48 - 8,
    );
  });
});
