import { describe, expect, it } from 'vitest';
import {
  clampLayout,
  computeLayout,
  dockToDialog,
  needsDialogRightLane,
  prefersBannerTour,
  TOUR_CARD_WIDTH,
  TOUR_DOCKED_WIDTH,
  TOUR_GAP,
  TOUR_MARGIN,
  TOUR_MOBILE_BANNER_MAX_HEIGHT,
  TOUR_MOBILE_BANNER_MAX_WIDTH,
  TOUR_RIGHT_LANE,
  TOUR_SHEET_MAX_HEIGHT,
  TOUR_SHEET_MAX_WIDTH,
  tourCardWidth,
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

  describe('viewport bounds and re-clamping invariants', () => {
    it('returns deterministic floating and docked card widths matching CSS bounds', () => {
      expect(tourCardWidth(false, { width: 1366, height: 768 })).toBe(TOUR_CARD_WIDTH);
      expect(tourCardWidth(true, { width: 1366, height: 768 })).toBe(TOUR_DOCKED_WIDTH);
      expect(tourCardWidth(false, { width: 320, height: 600 })).toBe(296);
      expect(tourCardWidth(true, { width: 320, height: 600 })).toBe(296);
    });

    it('re-clamps a layout when card width or height grows near viewport edges', () => {
      const vp = { width: 1366, height: 768 };
      // Simulates undocking from 312px to 344px at the right edge or growing taller near the bottom.
      const dockedRight = {
        ring: null,
        card: { top: 585, left: 1040 },
        placement: 'above' as const,
        arrow: 200,
        docked: false,
      };
      const clamped = clampLayout(dockedRight, TOUR_CARD_WIDTH, 220, vp);
      expect(clamped.card.left + TOUR_CARD_WIDTH).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
      expect(clamped.card.top + 220).toBeLessThanOrEqual(vp.height - TOUR_MARGIN);
      // Arrow tracks the horizontal shift so it still aims at the same anchor x.
      expect(clamped.card.left + clamped.arrow).toBe(dockedRight.card.left + dockedRight.arrow);

      const banner = {
        ring: null,
        card: { top: 0, left: 0 },
        placement: 'banner' as const,
        arrow: 0,
        docked: true,
      };
      expect(clampLayout(banner, TOUR_CARD_WIDTH, 220, vp)).toBe(banner);
    });

    it('keeps every computed non-banner card box strictly inside the viewport', () => {
      const cases: Array<{ target: RectLike | null; vp: ViewportSize; cardH: number }> = [
        { target: null, vp: { width: 1366, height: 768 }, cardH: 220 },
        { target: null, vp: { width: 360, height: 500 }, cardH: 240 },
        { target: rect(1280, 740, 80, 24), vp: { width: 1366, height: 768 }, cardH: 235 },
        { target: rect(1280, 920, 80, 24), vp: { width: 1366, height: 768 }, cardH: 235 },
        { target: rect(20, 10, 60, 28), vp: { width: 1024, height: 600 }, cardH: 220 },
      ];
      for (const { target, vp, cardH } of cases) {
        const cardW = tourCardWidth(false, vp);
        const layout = computeLayout(target, cardW, cardH, null, null, vp, 128);
        if (layout.placement === 'banner') continue;
        expect(layout.card.left).toBeGreaterThanOrEqual(0);
        expect(layout.card.top).toBeGreaterThanOrEqual(0);
        expect(layout.card.left + cardW).toBeLessThanOrEqual(vp.width);
        expect(layout.card.top + cardH).toBeLessThanOrEqual(vp.height);
      }
    });

    it('uses the top banner on mobile widths and short landscape heights, never on desktop test sizes', () => {
      expect(TOUR_MOBILE_BANNER_MAX_WIDTH).toBe(720);
      expect(TOUR_MOBILE_BANNER_MAX_HEIGHT).toBe(500);
      for (const mobile of [
        { width: 360, height: 740 },
        { width: 390, height: 844 },
        { width: 720, height: 800 },
        { width: 844, height: 390 },
      ]) {
        expect(prefersBannerTour(mobile)).toBe(true);
        const applyBtn = rect(240, 760, 120, 32);
        const stackedPanel = rect(0, 480, mobile.width, 320);
        const layout = computeLayout(applyBtn, 344, 160, null, stackedPanel, mobile, 128);
        expect(layout.placement).toBe('banner');
        expect(layout.docked).toBe(false);
        expect(layout.card).toEqual({ top: 0, left: 0 });
        expect(layout.ring).not.toBeNull();
      }
      for (const desktop of [
        { width: 760, height: 700 },
        { width: 1000, height: 680 },
        { width: 1024, height: 768 },
        { width: 1366, height: 768 },
      ]) {
        expect(prefersBannerTour(desktop)).toBe(false);
      }
    });

    it('places the floating card above a bottom-stacked tool panel on narrow desktop viewports', () => {
      const vp = { width: 760, height: 700 };
      const stackedPanel = rect(220, 380, 540, 290);
      const applyBtn = rect(600, 620, 120, 32);
      const layout = computeLayout(applyBtn, TOUR_CARD_WIDTH, 160, null, stackedPanel, vp, 128);
      expect(layout.placement).toBe('above');
      expect(layout.card.top + 160).toBeLessThanOrEqual(applyBtn.top - TOUR_GAP);
    });
  });
});
