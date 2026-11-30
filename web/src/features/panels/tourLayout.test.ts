import { describe, expect, it } from 'vitest';
import {
  computeLayout,
  dockToDialog,
  needsDialogRightLane,
  TOUR_DOCKED_WIDTH,
  TOUR_GAP,
  TOUR_MARGIN,
  TOUR_RIGHT_LANE,
  TOUR_SHEET_MAX_HEIGHT,
  TOUR_SHEET_MAX_WIDTH,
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
    // Mirrors `.dialogContent` and its size classes in `ui.module.css`, with an optional lane.
    const centered = (vp: ViewportSize, maxW: number, h: number, lane = 0) => {
      const w = Math.min(maxW, vp.width - 32 - lane);
      return rect((vp.width - lane - w) / 2, (vp.height - h) / 2, w, h);
    };
    const sheet = (vp: ViewportSize) => rect(0, 0, vp.width, vp.height);
    const closeOf = (r: RectLike) => rect(r.right - 44, r.top + 10, 28, 28);
    const lane = (r: RectLike, vp: ViewportSize) =>
      needsDialogRightLane({ rect: r, anchor: null }, vp);

    it('matches the full-screen sheet breakpoint', () => {
      expect(TOUR_SHEET_MAX_WIDTH).toBe(1120);
      expect(TOUR_SHEET_MAX_HEIGHT).toBe(700);
      expect(TOUR_RIGHT_LANE).toBe(326);
    });

    it('needs no right lane for dialogs that already fit beside the card', () => {
      const hd = { width: 1920, height: 1080 };
      expect(lane(centered(hd, 1240, 840), hd)).toBe(false);
      const laptop = { width: 1366, height: 768 };
      expect(lane(centered(laptop, 460, 220), laptop)).toBe(false);
      expect(lane(centered(laptop, 640, 520), laptop)).toBe(false);
      const small = { width: 1280, height: 800 };
      expect(lane(centered(small, 460, 220), small)).toBe(false);
    });

    it('keeps the right lane on once the dialog narrows into it', () => {
      const laptop = { width: 1366, height: 768 };
      for (const maxW of [960, 1240]) {
        expect(lane(centered(laptop, maxW, 600), laptop)).toBe(true);
        expect(lane(centered(laptop, maxW, 600, TOUR_RIGHT_LANE), laptop)).toBe(true);
      }
      expect(centered(laptop, 1240, 600, TOUR_RIGHT_LANE).width).toBe(1008);
      const small = { width: 1280, height: 800 };
      expect(lane(centered(small, 640, 520), small)).toBe(true);
      expect(centered(small, 1240, 600, TOUR_RIGHT_LANE).width).toBe(922);
      expect(lane(centered(small, 1240, 600, TOUR_RIGHT_LANE), small)).toBe(true);
    });

    it('leaves full-screen sheets to the banner', () => {
      for (const vp of [
        { width: 1024, height: 768 },
        { width: 760, height: 700 },
      ]) {
        expect(lane(sheet(vp), vp)).toBe(false);
      }
    });

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1280, height: 800 },
    ]) {
      it(`docks the floating card right of a laned dialog at ${vp.width}x${vp.height}`, () => {
        for (const maxW of [640, 960, 1240]) {
          const unlaned = centered(vp, maxW, Math.min(vp.height * 0.88, 820));
          const dialogRect = lane(unlaned, vp)
            ? centered(vp, maxW, unlaned.height, TOUR_RIGHT_LANE)
            : unlaned;
          const layout = dockToDialog(
            { rect: dialogRect, anchor: closeOf(dialogRect) },
            TOUR_DOCKED_WIDTH,
            CARD_H,
            vp,
          );
          expect(layout.placement).toBe('right');
          expect(layout.docked).toBe(true);
          expect(layout.ring).not.toBeNull();
          expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
          expect(layout.card.left + TOUR_DOCKED_WIDTH).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
        }
      });
    }

    for (const vp of [
      { width: 1024, height: 768 },
      { width: 760, height: 700 },
    ]) {
      it(`becomes a banner over full-screen sheets at ${vp.width}x${vp.height}`, () => {
        const layout = dockToDialog(
          { rect: sheet(vp), anchor: closeOf(sheet(vp)) },
          TOUR_DOCKED_WIDTH,
          CARD_H,
          vp,
        );
        expect(layout.placement).toBe('banner');
        expect(layout.docked).toBe(true);
        expect(layout.card).toEqual({ top: 0, left: 0 });
        expect(layout.ring).not.toBeNull();

        // Stays a banner after the sheet moves down under it.
        const shifted = rect(0, 56, vp.width, vp.height - 56);
        expect(
          dockToDialog({ rect: shifted, anchor: null }, TOUR_DOCKED_WIDTH, CARD_H, vp).placement,
        ).toBe('banner');
      });
    }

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
