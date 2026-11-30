import { describe, expect, it } from 'vitest';
import {
  computeLayout,
  dockToDialog,
  TOUR_DOCKED_WIDTH,
  TOUR_GAP,
  type RectLike,
  type ViewportSize,
} from './tourLayout';

function rect(left: number, top: number, width: number, height: number): RectLike {
  return { left, top, width, height, right: left + width, bottom: top + height };
}

const VIEWPORT = { width: 1366, height: 860 };

describe('tourLayout', () => {
  it('clears the open ribbon panel vertically when highlighting a ribbon tab', () => {
    // Top bar tab sits at y = 6..36; open ribbon panel extends down to y = 128.
    const fileTab = rect(340, 6, 56, 30);
    const openRibbonBottom = 128;

    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, openRibbonBottom);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBeGreaterThanOrEqual(openRibbonBottom + TOUR_GAP);
    // Ring still tightly wraps the tab itself.
    expect(layout.ring?.top).toBe(2);
    expect(layout.ring?.left).toBe(336);
  });

  it('anchors directly under the tab when the ribbon is collapsed', () => {
    const fileTab = rect(340, 6, 56, 30);
    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, null);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBe(fileTab.bottom + TOUR_GAP);
  });

  it('places the card to the left of an open right tool panel when targeting controls inside it', () => {
    const rightPanel = rect(960, 128, 406, 700);
    const applyBtn = rect(1200, 200, 120, 32);
    const layout = computeLayout(applyBtn, 344, 160, null, rightPanel, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(rightPanel.left - TOUR_GAP);
  });

  it('docks beside an open dialog and rings its exit button without overlapping the dialog', () => {
    const dialogRect = rect(383, 180, 600, 480);
    const saveBtn = rect(880, 610, 80, 32);
    const layout = dockToDialog(
      { rect: dialogRect, anchor: saveBtn },
      312,
      160,
      VIEWPORT,
    );
    expect(layout.docked).toBe(true);
    expect(layout.placement).toBe('right');
    expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
    expect(layout.ring).not.toBeNull();
  });

  it('places wide manuscript blocks in the left margin clear of the editor', () => {
    const blockCard = rect(420, 180, 680, 220);
    const layout = computeLayout(blockCard, 344, 160, null, null, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(blockCard.left - TOUR_GAP);
  });

  describe('docking to large dialogs', () => {
    const CARD_H = 190;
    const LAPTOPS: ViewportSize[] = [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
    ];
    // Book Options / Impose Options (xl) and Illustrations (wide) at each laptop size; at 1024
    // wide both are full-screen sheets.
    const largeDialogs = (vp: ViewportSize) => {
      const xlW = Math.min(1240, vp.width - 32);
      const xlH = Math.min(vp.height * 0.88, 840, vp.height - 32);
      const wideW = Math.min(960, vp.width - 32);
      const wideH = Math.min(vp.height * 0.88, 820);
      const centered = (w: number, h: number) => rect((vp.width - w) / 2, (vp.height - h) / 2, w, h);
      return vp.width <= 1120
        ? [rect(0, 0, vp.width, vp.height)]
        : [centered(xlW, xlH), centered(wideW, wideH)];
    };

    for (const vp of LAPTOPS) {
      it(`becomes a banner over wide, xl, and full-screen dialogs at ${vp.width}x${vp.height}`, () => {
        for (const dialogRect of largeDialogs(vp)) {
          const close = rect(dialogRect.right - 44, dialogRect.top + 10, 28, 28);
          const layout = dockToDialog({ rect: dialogRect, anchor: close }, TOUR_DOCKED_WIDTH, CARD_H, vp);
          expect(layout.placement).toBe('banner');
          expect(layout.docked).toBe(true);
          expect(layout.card).toEqual({ top: 0, left: 0 });
          expect(layout.ring).not.toBeNull();
        }
      });

      it(`stays a banner after the dialog moves down under it at ${vp.width}x${vp.height}`, () => {
        const bannerH = 56;
        for (const dialogRect of largeDialogs(vp)) {
          const fullScreen = dialogRect.height === vp.height;
          const shifted = fullScreen
            ? rect(dialogRect.left, bannerH, dialogRect.width, vp.height - bannerH)
            : rect(dialogRect.left, dialogRect.top + bannerH / 2, dialogRect.width, dialogRect.height);
          const layout = dockToDialog({ rect: shifted, anchor: null }, TOUR_DOCKED_WIDTH, CARD_H, vp);
          expect(layout.placement).toBe('banner');
          expect(layout.docked).toBe(true);
        }
      });
    }

    it('keeps side docking for small dialogs such as Rename and Settings', () => {
      const vp = { width: 1366, height: 768 };
      for (const [w, h] of [
        [460, 220],
        [640, 520],
      ]) {
        const dialogRect = rect((vp.width - w) / 2, (vp.height - h) / 2, w, h);
        const close = rect(dialogRect.right - 44, dialogRect.top + 10, 28, 28);
        const layout = dockToDialog({ rect: dialogRect, anchor: close }, TOUR_DOCKED_WIDTH, CARD_H, vp);
        expect(layout.placement).toBe('right');
        expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
      }
    });

    it('docks below a short dialog with no side room', () => {
      const vp = { width: 760, height: 700 };
      const dialogRect = rect(150, 240, 460, 220);
      const save = rect(510, 416, 80, 32);
      const layout = dockToDialog({ rect: dialogRect, anchor: save }, TOUR_DOCKED_WIDTH, CARD_H, vp);
      expect(layout.placement).toBe('below');
      expect(layout.card.top).toBe(dialogRect.bottom + TOUR_GAP);
    });
  });
});
