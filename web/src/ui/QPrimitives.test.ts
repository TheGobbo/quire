import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { QPreviewStage } from './QPreviewStage';
import {
  QSectionHeading,
  TOAST_DOCK_MIN_BODY_PX,
  TOAST_LANE_MIN_PX,
  toastBottomSheetLift,
  toastDockMaxWidth,
  toastDockPlacement,
  toastFitsFooterRow,
  toastFitsOverBody,
  toastFooterLane,
  toastOutsideSlots,
  toastStackTouchesDialog,
} from './QPrimitives';

const box = (left: number, top: number, width: number, height: number) => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
});

const TOAST_W = 400;

describe('toast over an open dialog', () => {
  // The stack at its usual bottom-centre place, 400px wide (narrower on a narrow viewport).
  const stackAt = (viewport: { width: number; height: number }, height = 48) => {
    const width = Math.min(TOAST_W, viewport.width - 28);
    return box((viewport.width - width) / 2, viewport.height - 36 - height, width, height);
  };

  it('leaves the stack at its usual place when it does not touch the dialog', () => {
    // A short centered dialog at 1366x768 ends above the stack.
    expect(toastStackTouchesDialog(stackAt({ width: 1366, height: 768 }), box(363, 200, 640, 300))).toBe(false);
    // A small dialog beside the stack.
    expect(toastStackTouchesDialog(stackAt({ width: 1366, height: 768 }), box(900, 300, 400, 450))).toBe(false);
  });

  it('caps the width at the stack width and inside the dialog', () => {
    expect(toastDockMaxWidth(640, TOAST_W)).toBe(TOAST_W);
    expect(toastDockMaxWidth(300, TOAST_W)).toBe(300 - 24);
    expect(toastDockMaxWidth(10, TOAST_W)).toBe(0);
  });

  it('fits a notice over a body only when the body keeps its floor uncovered', () => {
    // A 280px confirm (60px header, 51px footer) has a 169px body: room for one notice, not three.
    expect(toastFitsOverBody(42, 169)).toBe(true);
    expect(toastFitsOverBody(200, 169)).toBe(false);
    // A 200px confirm's 89px body is already below the floor.
    expect(toastFitsOverBody(42, 89)).toBe(false);
    expect(toastFitsOverBody(0, TOAST_DOCK_MIN_BODY_PX)).toBe(false);
    // A taller stack never fits where a shorter one does not.
    for (let body = 0; body <= 600; body += 7) {
      expect(toastFitsOverBody(200, body) && !toastFitsOverBody(42, body)).toBe(false);
    }
  });

  const viewports = [
    { width: 1366, height: 768 },
    { width: 1280, height: 800 },
    { width: 1024, height: 768 },
    { width: 760, height: 700 },
    { width: 390, height: 844 },
    { width: 844, height: 390 },
  ];

  it('keeps outside notices clear of the dialog, tutorial rail and unsafe screen edges', () => {
    for (const { width, height } of viewports) {
      for (const rail of [0, 164]) {
        const available = width - rail;
        for (const margin of [0, 16, available / 3]) {
          for (const gap of [0, 16, 110.5]) {
            const dialog = box(margin, gap, available - 2 * margin, height - 2 * gap);
            for (const safe of [box(0, 0, width, height), box(18, 14, width - 65, height - 48)]) {
              const slots = toastOutsideSlots(dialog, safe);
              for (const slot of slots) {
                expect(slot.left).toBeGreaterThanOrEqual(safe.left);
                expect(slot.right).toBeLessThanOrEqual(Math.min(available, safe.right));
                expect(slot.top).toBeGreaterThanOrEqual(safe.top);
                expect(slot.bottom).toBeLessThanOrEqual(safe.bottom);
                expect(toastStackTouchesDialog(slot, dialog)).toBe(false);
                if (slot.position === 'below') {
                  expect(slot.left + slot.right).toBeCloseTo(dialog.left + dialog.right);
                }
              }
              if (!gap && !margin) expect(slots).toEqual([]);
            }
          }
        }
      }
    }
  });

  it('uses the safe upper margin of bottom-aligned dialogs', () => {
    for (const { width, height } of viewports) {
      for (const inset of [0, 24, 68]) {
        const safe = box(inset, 16, width - inset, height - 16);
        const sheet = box(0, height / 2, width, height / 2);
        const above = toastOutsideSlots(sheet, safe).find((slot) => slot.position === 'above')!;
        expect(above.left).toBeGreaterThanOrEqual(safe.left);
        expect(above.right).toBeLessThanOrEqual(safe.right);
        expect(above.top).toBeGreaterThanOrEqual(safe.top);
        expect(above.bottom).toBeLessThan(sheet.top);
        expect(above.bottom - above.top).toBeGreaterThan(96);
      }
    }
  });

  it('tries a dialog-width row before a wider one and then a side stack', () => {
    const dialog = box(200, 52, 460, 640);
    const slots = toastOutsideSlots(dialog, box(0, 0, 860, 744));
    expect(slots.map((slot) => slot.position)).toEqual(['below', 'below', 'beside']);
    expect(slots[0]).toMatchObject({ left: dialog.left, right: dialog.right });
    expect(slots[1].left).toBeLessThan(slots[0].left);
  });

  it('puts the stack above the footer, inside the dialog, leaving the floor of the body uncovered', () => {
    for (const viewport of viewports) {
      for (const inset of [0, 20, 63]) {
        // From a full-height dialog down to a short confirm.
        for (const height of [viewport.height - 2 * inset, 420, 280, 200]) {
          if (height > viewport.height - 2 * inset) continue;
          const dialog = box(inset, viewport.height - inset - height, viewport.width - 2 * inset, height);
          const bodyTop = dialog.top + 60;
          const footerTop = dialog.bottom - 51;
          const place = toastDockPlacement(dialog, footerTop, viewport);
          const stackBottom = viewport.height - place.insetBlockEndPx;
          expect(stackBottom).toBeLessThanOrEqual(footerTop);
          expect(place.leftPx).toBeGreaterThanOrEqual(dialog.left);
          expect(viewport.width - place.rightPx).toBeLessThanOrEqual(dialog.right);
          for (const stackHeight of [40, 49.6, 111.6, 200]) {
            if (!toastFitsOverBody(stackHeight, footerTop - bodyTop)) continue;
            expect(stackBottom - Math.ceil(stackHeight) - bodyTop).toBeGreaterThanOrEqual(TOAST_DOCK_MIN_BODY_PX);
          }
        }
      }
    }
  });

  it('centres the stack on its dialog, wherever the dialog sits', () => {
    const viewport = { width: 1366, height: 768 };
    for (const dialog of [box(363, 40, 640, 700), box(20, 60, 900, 680), box(700, 100, 460, 600)]) {
      const place = toastDockPlacement(dialog, dialog.bottom - 51, viewport);
      const centre = (place.leftPx + viewport.width - place.rightPx) / 2;
      expect(Math.abs(centre - (dialog.left + dialog.right) / 2)).toBeLessThanOrEqual(1);
      expect(viewport.width - place.rightPx - place.leftPx).toBe(dialog.right - dialog.left - 24);
    }
  });
});

describe('a notice in a dialog footer row', () => {
  it('takes the widest stretch the row leaves free, clear of its content', () => {
    // Illustrations at 1366: Show in Text, Show in Spread, Reset and Close sit at the right.
    const lane = toastFooterLane({ left: 80, right: 1286 }, [
      [1141, 1221],
      [865, 984],
      [1230, 1286],
      [991, 1125],
    ]);
    expect(lane).toEqual({ left: 80, right: 865 - 12 });
    // Between two groups, when that is the widest.
    expect(toastFooterLane({ left: 0, right: 900 }, [[0, 100], [600, 900]])).toEqual({ left: 112, right: 588 });
    // A row with nothing in it is free from edge to edge.
    expect(toastFooterLane({ left: 20, right: 520 }, [])).toEqual({ left: 20, right: 520 });
  });

  it('offers a narrow gap for measurement without reducing clearance around actions', () => {
    for (const width of [0, 1, 50, TOAST_LANE_MIN_PX - 1]) {
      const row = { left: 0, right: 224 + width };
      const actions = [[0, 100], [124 + width, row.right]] as const;
      expect(toastFooterLane(row, actions)).toBeNull();
      expect(toastFooterLane(row, actions, 0)).toEqual(width ? { left: 112, right: 112 + width } : null);
    }
  });

  it('holds no notice when the row leaves less than the narrowest notice free', () => {
    // A phone footer full of buttons.
    expect(toastFooterLane({ left: 16, right: 374 }, [[16, 120], [128, 250], [258, 374]])).toBeNull();
    // A button ending at 100 keeps 12px; the row's own edge keeps none (its padding is outside).
    const edge = 112 + TOAST_LANE_MIN_PX;
    expect(toastFooterLane({ left: 0, right: edge - 1 }, [[0, 100]])).toBeNull();
    expect(toastFooterLane({ left: 0, right: edge }, [[0, 100]])).toEqual({ left: 112, right: edge });
  });
});

describe('the compact row of notices', () => {
  it('fits only when the full content clears both the row edges and the actions', () => {
    for (const height of [34, 42, 56]) {
      const row = height + 4;
      expect(toastFitsFooterRow(height, row, 0)).toBe(true);
      expect(toastFitsFooterRow(height, row - 1, 0)).toBe(false);
      expect(toastFitsFooterRow(height, row, 1)).toBe(false);
      expect(toastFitsFooterRow(0, row, 0)).toBe(false);
    }
  });
});

describe('toastBottomSheetLift', () => {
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

  it('keeps an undocked stack clear of a dialog footer wherever the footer sits', () => {
    for (const viewportHeight of [390, 700, 768, 844]) {
      for (const stackHeight of [48, 120, 200]) {
        for (let footerTop = 100; footerTop + 56 <= viewportHeight; footerTop += 37) {
          const lift = toastBottomSheetLift([{ top: footerTop, height: 56 }], stackHeight, viewportHeight);
          const stackTop = viewportHeight - lift - stackHeight;
          const stackBottom = viewportHeight - lift;
          // The stack ends above the footer, or (when no room is left) stays on screen.
          if (footerTop - 8 >= stackHeight + 8) expect(stackBottom).toBeLessThanOrEqual(footerTop - 8);
          expect(stackTop).toBeGreaterThanOrEqual(8);
        }
      }
    }
  });
});

describe('QSectionHeading and QPreviewStage kit contracts', () => {
  it('renders QSectionHeading as text with hairline rule and omits leading glyphs', () => {
    const html = renderToStaticMarkup(
      createElement(QSectionHeading, {
        label: 'Typography',
        ruled: true,
        icon: createElement('svg', { 'data-testid': 'ignored-glyph' }),
        badge: createElement('span', null, '2'),
      }),
    );
    expect(html).toContain('data-q-slot="section-heading"');
    expect(html).toContain('data-ruled=""');
    expect(html).toContain('Typography');
    expect(html).not.toContain('<svg');
    expect(html).not.toContain('ignored-glyph');
  });

  it('wraps QPreviewStage children in the paper pool slot only when paper is set', () => {
    const plain = renderToStaticMarkup(createElement(QPreviewStage, { children: 'Plain figure' }));
    expect(plain).not.toContain('data-q-slot="preview-paper"');

    const withPaper = renderToStaticMarkup(createElement(QPreviewStage, { paper: true, children: 'Cream page' }));
    expect(withPaper).toContain('data-q-slot="preview-paper"');
    expect(withPaper).toContain('Cream page');
  });
});
