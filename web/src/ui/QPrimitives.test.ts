import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { QPreviewStage } from './QPreviewStage';
import {
  QSectionHeading,
  TOAST_DOCK_MIN_BODY_PX,
  toastBottomSheetLift,
  toastDockMaxWidth,
  toastDockPlacement,
  toastFitsOverBody,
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

  it('never covers the body down to less than its floor', () => {
    for (let body = 0; body <= 600; body += 7) {
      for (const stackHeight of [0, 42, 49.6, 111.6, 200]) {
        const covered = Math.ceil(stackHeight) + 16;
        expect(toastFitsOverBody(stackHeight, body)).toBe(body - covered >= TOAST_DOCK_MIN_BODY_PX);
      }
    }
  });

  /**
   * Places the stack the way useToastPlacement does: over the body's lower edge, just above the
   * footer, falling back to one notice and then to no placement. The dialog never changes.
   */
  const placeOver = (
    viewport: { width: number; height: number },
    dialog: ReturnType<typeof box>,
    header: number,
    footer: number,
    stackHeight: number,
    newestHeight: number,
  ) => {
    const body = dialog.bottom - dialog.top - header - footer;
    if (!toastStackTouchesDialog(stackAt(viewport, stackHeight), dialog)) return null;
    let shown = stackHeight;
    if (!toastFitsOverBody(stackHeight, body)) {
      shown = newestHeight;
      if (!toastFitsOverBody(newestHeight, body)) return null;
    }
    const footerTop = dialog.bottom - footer;
    const place = toastDockPlacement(dialog, footerTop, viewport);
    // The widest the stack can be; the CSS centres it between the two insets.
    const width = toastDockMaxWidth(dialog.right - dialog.left, TOAST_W);
    const left = (place.leftPx + viewport.width - place.rightPx - width) / 2;
    const stackBottom = viewport.height - place.insetBlockEndPx;
    return {
      headerBottom: dialog.top + header,
      footerTop,
      stack: { left, right: left + width, top: stackBottom - shown, bottom: stackBottom },
    };
  };

  const viewports = [
    { width: 1366, height: 768 },
    { width: 1280, height: 800 },
    { width: 1024, height: 768 },
    { width: 760, height: 700 },
    { width: 390, height: 844 },
    { width: 844, height: 390 },
  ];

  it('sits over the body, above the footer, and leaves a readable part of the body uncovered', () => {
    for (const viewport of viewports) {
      for (const inset of [0, 20, 63]) {
        // From a full-height dialog down to a short confirm.
        for (const height of [viewport.height - 2 * inset, 420, 280, 200]) {
          if (height > viewport.height - 2 * inset) continue;
          const top = viewport.height - inset - height;
          const dialog = box(inset, top, viewport.width - 2 * inset, height);
          for (const stackHeight of [40, 49.6, 111.6, 200]) {
            const layout = placeOver(viewport, dialog, 60, 51, stackHeight, 42);
            if (!layout) continue;
            expect(layout.stack.bottom).toBeLessThanOrEqual(layout.footerTop);
            expect(layout.stack.top - layout.headerBottom).toBeGreaterThanOrEqual(TOAST_DOCK_MIN_BODY_PX);
            expect(layout.stack.left).toBeGreaterThanOrEqual(dialog.left);
            expect(layout.stack.right).toBeLessThanOrEqual(dialog.right);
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

  it('shows one notice when the whole stack would cover too much of the body, and none over a body too short for one', () => {
    // 760x700, three notices (200px) and a 280px confirm whose body is 169px.
    const viewport = { width: 760, height: 700 };
    const confirm = box(150, 700 - 16 - 280, 460, 280);
    const body = 280 - 60 - 51;
    expect(toastStackTouchesDialog(stackAt(viewport, 200), confirm)).toBe(true);
    expect(toastFitsOverBody(200, body)).toBe(false);
    const layout = placeOver(viewport, confirm, 60, 51, 200, 42)!;
    expect(layout).not.toBeNull();
    expect(layout.stack.bottom - layout.stack.top).toBe(42);
    // A body with no room for one notice keeps the stack at its usual place.
    expect(placeOver(viewport, box(150, 700 - 16 - 200, 460, 200), 60, 51, 200, 42)).toBeNull();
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
